//! Text in a picture: reading it (splash-ocr, on this computer), and what can
//! be done with it. Which part is selected is the canvas's (viewer.rs).

use crate::image::Turn;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
pub use splash_ocr_client::{Moment, Spot, Text};
use splash_ocr_client as ocr;
use std::path::Path;

/// Without splash-ocr a picture is only a picture.
pub fn available() -> bool {
    ocr::available()
}

/// The place in the picture of what is at `p` when it is held like this.
pub fn unturned(p: [f64; 2], size: (f64, f64), turn: Turn) -> [f64; 2] {
    let (w, h) = size;
    let [x, y] = p;
    let [x, y] = match turn.quarters % 4 {
        0 => [x, y],
        1 => [y, h - x],
        2 => [w - x, h - y],
        _ => [w - y, x],
    };
    if turn.mirrored { [w - x, y] } else { [x, y] }
}

/// The pixels as the picture is held: width, height, and 4 bytes for each.
fn held(pixels: &[u8], (w, h): (usize, usize), turn: Turn) -> (usize, usize, Vec<u8>) {
    if turn == Turn::default() {
        return (w, h, pixels.to_vec());
    }
    let (tw, th) = if turn.quarters % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = Vec::with_capacity(pixels.len());
    for y in 0..th {
        for x in 0..tw {
            let [px, py] = unturned([x as f64 + 0.5, y as f64 + 0.5], (w as f64, h as f64), turn);
            let at = (py as usize * w + px as usize) * 4;
            out.extend_from_slice(&pixels[at..at + 4]);
        }
    }
    (tw, th, out)
}

/// Where a picture comes from: its file, and for a video the moment. What it
/// says is kept there, so it is read only once.
pub type Source<'a> = Option<(&'a Path, Moment)>;

pub fn kept(from: Source) -> Option<Text> {
    from.and_then(|(file, at)| ocr::kept(file, at))
}

/// What the picture says, held like this; the places are the picture's own.
/// For a thread; it stops when the picture is not `wanted` any longer.
pub fn read(t: &gdk::Texture, turn: Turn, from: Source, wanted: impl Fn() -> bool + Sync) -> Result<Text, String> {
    if let Some(t) = kept(from) {
        return Ok(t);
    }
    let (w, h, pixels) = pixels(t);
    read_pixels(&pixels, (w, h), turn, from, wanted)
}

/// 4 bytes for each, red first. For a thread.
pub fn pixels(t: &gdk::Texture) -> (usize, usize, Vec<u8>) {
    let (w, h) = (t.width() as usize, t.height() as usize);
    let mut d = gdk::TextureDownloader::new(t);
    d.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = d.download_bytes();
    let pixels = if stride == w * 4 { bytes.to_vec() } else { bytes.chunks(stride).take(h).flat_map(|r| &r[..w * 4]).copied().collect() };
    (w, h, pixels)
}

/// The same for 4 bytes a pixel, red first. It does not look what was kept.
pub fn read_pixels(pixels: &[u8], (w, h): (usize, usize), turn: Turn, from: Source, wanted: impl Fn() -> bool + Sync) -> Result<Text, String> {
    let (tw, th, pixels) = held(pixels, (w, h), turn);
    let mut text = ocr::read_while(&ocr::picture(tw as u32, th as u32, &pixels), wanted)?;
    for p in text.lines.iter_mut().flat_map(|l| &mut l.quad) {
        *p = unturned(*p, (w as f64, h as f64), turn);
    }
    if let Some((file, at)) = from {
        ocr::keep(file, at, &text);
    }
    Ok(text)
}

/// Runs a program as the desktop does, with `arg` as it is.
fn start(app: &gio::AppInfo, arg: &str) -> Result<(), glib::Error> {
    let program = app.executable();
    let line = format!("{} {}", glib::shell_quote(&program).to_string_lossy(), glib::shell_quote(arg).to_string_lossy());
    let context = gdk::Display::default().map(|d| d.app_launch_context());
    gio::AppInfo::create_from_commandline(line.replace('%', "%%"), Some(&app.name()), gio::AppInfoCreateFlags::SUPPORTS_STARTUP_NOTIFICATION)?.launch(&[], context.as_ref())
}

fn open(app: Option<gio::AppInfo>, uri: &str) -> Result<(), glib::Error> {
    let context = gdk::Display::default().map(|d| d.app_launch_context());
    match app {
        Some(a) => a.launch_uris(&[uri], context.as_ref()),
        None => gio::AppInfo::launch_default_for_uri(uri, context.as_ref()),
    }
}

/// The browser, and whether it is Surf.
fn browser() -> (Option<gio::AppInfo>, bool) {
    let app = gio::AppInfo::default_for_uri_scheme("https");
    let surf = app.as_ref().is_some_and(|a| a.id().is_some_and(|i| i == "com.splashos.Surf.desktop"));
    (app, surf)
}

/// Looks the words up: Surf with the search engine that is set there.
pub fn search(words: &str) -> Result<(), String> {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    match browser() {
        (Some(app), true) => start(&app, &format!("--search={words}")),
        (app, _) => open(app, &format!("https://duckduckgo.com/?q={}", ocr::quoted(&words))),
    }
    .map_err(|e| e.message().to_string())
}

/// Opens the text as a page on this computer. Surf sees what it is for, and
/// translates it here too; another browser offers what it has for that.
pub fn translate(paragraphs: &[String]) -> Result<(), String> {
    let page = ocr::save_page(paragraphs).map_err(|e| e.to_string())?;
    open(browser().0, &gio::File::for_path(&page).uri()).map_err(|e| e.message().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turned() {
        // 2 wide, 1 high: a b
        let p = [1, 1, 1, 1, 2, 2, 2, 2];
        let first = |quarters, mirrored| {
            let (w, h, out) = held(&p, (2, 1), Turn { quarters, mirrored });
            (w, h, out[0], out[4])
        };
        assert_eq!(first(0, false), (2, 1, 1, 2));
        assert_eq!(first(0, true), (2, 1, 2, 1));
        // clockwise: what was left is above
        assert_eq!(first(1, false), (1, 2, 1, 2));
        assert_eq!(first(2, false), (2, 1, 2, 1));
        assert_eq!(first(3, false), (1, 2, 2, 1));
        // mirrored first, then turned
        assert_eq!(first(1, true), (1, 2, 2, 1));
    }
}
