//! Saving the online video that plays (Ctrl+S). SplashOS Downloads does it: it
//! says what the address can be saved as, its rules say where that goes (and
//! whether to ask), and it fetches it, with yt-dlp for the pages of videos.

use crate::gui::Window;
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub const NAME: &str = "com.splashos.Downloads";
pub const PATH: &str = "/com/splashos/Downloads";
pub const IFACE: &str = "com.splashos.Downloads1";

/// What an address can be saved as: id, label, extension.
type Choice = (String, String, String);

thread_local! {
    /// what is being asked about: the keys can be pressed again meanwhile
    static BUSY: RefCell<HashSet<String>> = RefCell::default();
}

/// Whether this is online, in a way Downloads knows.
pub fn online(uri: &str) -> bool {
    uri.starts_with("https://") || uri.starts_with("http://")
}

async fn call(method: &str, args: Option<glib::Variant>) -> Result<glib::Variant, String> {
    let gone = |e: glib::Error| {
        eprintln!("splash-media: Downloads: {e}");
        match gio::DBusError::remote_error(&e) {
            Some(name) if name.starts_with(NAME) => {
                let mut e = e;
                gio::DBusError::strip_remote_error(&mut e);
                e.message().to_string()
            }
            _ => "SplashOS Downloads does not answer.".to_string(),
        }
    };
    let bus = gio::bus_get_future(gio::BusType::Session).await.map_err(gone)?;
    // (yt-dlp's first start takes a few seconds)
    bus.call_future(Some(NAME), PATH, IFACE, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 30_000).await.map_err(gone)
}

/// The one to take: the video (yt-dlp takes the sound where a site has only
/// that), or the file itself. Not the web page around it. Whether the player
/// shows a picture says nothing: without OpenGL it never does.
fn choose(all: &[Choice]) -> Option<&Choice> {
    let find = |id: &str| all.iter().find(|c| c.0 == id);
    find("video").or_else(|| find("file"))
}

/// A file name from a title: no slashes, not hidden, not too long for a disk
/// (255 bytes, and yt-dlp adds to it while it downloads).
fn file_name(title: &str, extension: &str) -> String {
    let clean: String = title.chars().map(|c| if c == '/' || c.is_control() { '-' } else { c }).collect();
    let mut stem = String::new();
    for c in clean.trim().trim_start_matches('.').chars() {
        if stem.len() + c.len_utf8() > 180 {
            break;
        }
        stem.push(c);
    }
    let stem = if stem.trim().is_empty() { "video" } else { stem.trim_end() };
    if extension.is_empty() { stem.to_string() } else { format!("{stem}.{extension}") }
}

/// This name in the folder, or with a number when it is taken.
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let (stem, dot) = name.rsplit_once('.').map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    (1..).map(|n| folder.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){dot}") })).find(|p| !p.exists()).expect("some number is free")
}

impl Window {
    /// Saves what plays, when it is online.
    pub fn save_playing(self: &Rc<Self>) {
        let n = self.player.now.borrow().clone();
        if !online(&n.uri) || !BUSY.with_borrow_mut(|b| b.insert(n.uri.clone())) {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            let done = me.save(&n.uri, &n.title).await;
            BUSY.with_borrow_mut(|b| b.remove(&n.uri));
            match done {
                Ok(Some(name)) => {
                    let toast = adw::Toast::builder().title(glib::markup_escape_text(&format!("Downloading “{name}”"))).button_label("_Show").build();
                    toast.connect_button_clicked(|_| {
                        glib::spawn_future_local(call("Show", None));
                    });
                    me.toast(toast);
                }
                Ok(None) => {}
                Err(e) => me.toast(adw::Toast::new(&glib::markup_escape_text(&e))),
            }
        });
    }

    /// The name it is saved as; None when the user does not want it after all.
    async fn save(&self, uri: &str, title: &str) -> Result<Option<String>, String> {
        let odd = || "SplashOS Downloads gave an answer Media does not know.".to_string();
        let (all,) = call("Detect", Some((uri,).to_variant())).await?.get::<(Vec<Choice>,)>().ok_or_else(odd)?;
        let (what, _, extension) = choose(&all).ok_or("This cannot be saved.")?;
        let name = file_name(title.strip_suffix(&format!(".{extension}")).unwrap_or(title), extension);
        let (folder, ask) = call("Plan", Some((uri, uri, name.as_str(), "").to_variant())).await?.get::<(String, bool)>().ok_or_else(odd)?;
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut path = free_path(&folder, &name);
        if ask {
            let dialog = gtk::FileDialog::builder().title("Save Video").initial_folder(&gio::File::for_path(&folder)).initial_name(&name).modal(true).build();
            let Ok(file) = dialog.save_future(Some(&self.window)).await else { return Ok(None) };
            path = file.path().ok_or("It can only be saved on this computer.")?;
        }
        call("Fetch", Some((uri, what.as_str(), path.to_str().ok_or("This name cannot be used.")?).to_variant())).await?;
        Ok(Some(path.file_name().unwrap_or_default().to_string_lossy().into_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_to_take() {
        let c = |ids: &[&str]| ids.iter().map(|i| (i.to_string(), String::new(), "x".to_string())).collect::<Vec<_>>();
        let id = |ids: &[&str]| choose(&c(ids)).map(|c| c.0.clone());
        assert_eq!(id(&["audio", "video", "page"]).as_deref(), Some("video"));
        assert_eq!(id(&["file"]).as_deref(), Some("file"));
        assert_eq!(id(&["page", "page-html"]), None);
        assert!(online("https://x/y") && online("http://x/y") && !online("file:///x") && !online("rtsp://x") && !online(""));
    }

    #[test]
    fn names() {
        assert_eq!(file_name("AC/DC: Live\n", "mp4"), "AC-DC: Live-.mp4");
        assert_eq!(file_name("..hidden", "mp4"), "hidden.mp4");
        assert_eq!(file_name(" ", "m4a"), "video.m4a");
        let long = file_name(&"é".repeat(300), "mp4");
        assert!(long.len() <= 184 && long.ends_with("é.mp4"));
        let dir = std::env::temp_dir().join(format!("splash-media-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, "a.b.mp4"), dir.join("a.b.mp4"));
        std::fs::write(dir.join("a.b.mp4"), "").unwrap();
        assert_eq!(free_path(&dir, "a.b.mp4"), dir.join("a.b (2).mp4"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
