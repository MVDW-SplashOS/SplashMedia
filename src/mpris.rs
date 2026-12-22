//! MPRIS: the media card in the quick settings, media keys and headset
//! buttons control the player.

use crate::player::{Now, Player};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const XML: &str = r#"<node>
<interface name="org.mpris.MediaPlayer2">
 <method name="Raise"/><method name="Quit"/>
 <property name="CanQuit" type="b" access="read"/><property name="CanRaise" type="b" access="read"/><property name="HasTrackList" type="b" access="read"/>
 <property name="Identity" type="s" access="read"/><property name="DesktopEntry" type="s" access="read"/>
 <property name="SupportedUriSchemes" type="as" access="read"/><property name="SupportedMimeTypes" type="as" access="read"/>
</interface>
<interface name="org.mpris.MediaPlayer2.Player">
 <method name="Next"/><method name="Previous"/><method name="Pause"/><method name="PlayPause"/><method name="Stop"/><method name="Play"/>
 <method name="Seek"><arg name="Offset" type="x" direction="in"/></method>
 <method name="SetPosition"><arg name="TrackId" type="o" direction="in"/><arg name="Position" type="x" direction="in"/></method>
 <method name="OpenUri"><arg name="Uri" type="s" direction="in"/></method>
 <signal name="Seeked"><arg name="Position" type="x"/></signal>
 <property name="PlaybackStatus" type="s" access="read"/><property name="Rate" type="d" access="readwrite"/><property name="Metadata" type="a{sv}" access="read"/>
 <property name="Volume" type="d" access="readwrite"/><property name="Position" type="x" access="read"/>
 <property name="MinimumRate" type="d" access="read"/><property name="MaximumRate" type="d" access="read"/>
 <property name="CanGoNext" type="b" access="read"/><property name="CanGoPrevious" type="b" access="read"/><property name="CanPlay" type="b" access="read"/>
 <property name="CanPause" type="b" access="read"/><property name="CanSeek" type="b" access="read"/><property name="CanControl" type="b" access="read"/>
</interface>
</node>"#;

const TRACK: &str = "/com/splashos/Player/track";

fn micro(seconds: f64) -> i64 {
    (seconds * 1e6) as i64
}

fn metadata(n: &Now) -> glib::Variant {
    let mut m: HashMap<&str, glib::Variant> = HashMap::new();
    let id = if n.uri.is_empty() { "/org/mpris/MediaPlayer2/TrackList/NoTrack" } else { TRACK };
    if let Ok(p) = glib::variant::ObjectPath::try_from(id.to_string()) {
        m.insert("mpris:trackid", p.to_variant());
    }
    if !n.uri.is_empty() {
        m.insert("xesam:title", n.title.to_variant());
        m.insert("xesam:url", n.uri.to_variant());
        if n.duration > 0.0 {
            m.insert("mpris:length", micro(n.duration).to_variant());
        }
        let by = crate::player::by(n);
        if !by.is_empty() {
            m.insert("xesam:artist", vec![by.to_string()].to_variant());
        }
        if !n.album.is_empty() {
            m.insert("xesam:album", n.album.to_variant());
        }
        if !n.picture.is_empty() {
            m.insert("mpris:artUrl", n.picture.to_variant());
        }
    }
    m.to_variant()
}

fn status(n: &Now) -> &'static str {
    match n {
        n if n.uri.is_empty() => "Stopped",
        n if n.playing => "Playing",
        _ => "Paused",
    }
}

fn property(p: &Player, name: &str) -> glib::Variant {
    let n = p.now.borrow();
    match name {
        "CanQuit" | "CanRaise" | "CanControl" => true.to_variant(),
        "HasTrackList" => false.to_variant(),
        "Identity" => "Media".to_variant(),
        "DesktopEntry" => crate::APP_ID.to_variant(),
        "SupportedUriSchemes" => vec!["file", "http", "https"].to_variant(),
        "SupportedMimeTypes" => Vec::<String>::new().to_variant(),
        "PlaybackStatus" => status(&n).to_variant(),
        "Metadata" => metadata(&n),
        "Rate" => p.mpv.number("speed").to_variant(),
        "MinimumRate" => 0.25f64.to_variant(),
        "MaximumRate" => 4f64.to_variant(),
        "Volume" => (p.mpv.number("volume") / 100.0).to_variant(),
        "Position" => micro(p.position.get()).to_variant(),
        "CanGoNext" => (!n.uri.is_empty() && !n.last).to_variant(),
        "CanGoPrevious" => (!n.uri.is_empty() && !n.first).to_variant(),
        // CanPlay, CanPause, CanSeek
        _ => (!n.uri.is_empty()).to_variant(),
    }
}

fn call(p: &Rc<Player>, name: &str, args: &glib::Variant) {
    let number = |i| args.try_child_value(i).and_then(|v| v.get::<i64>()).unwrap_or(0) as f64 / 1e6;
    match name {
        "Next" => p.mpv.command(&["playlist-next"]),
        "Previous" => p.mpv.command(&["playlist-prev"]),
        "Pause" => p.mpv.set("pause", "yes"),
        "Play" => p.mpv.set("pause", "no"),
        "PlayPause" => p.toggle(),
        "Stop" => p.stop(),
        "Seek" => p.seek_to((p.position.get() + number(0)).max(0.0)),
        "SetPosition" => {
            let at = number(1);
            if (0.0..=p.now.borrow().duration).contains(&at) {
                p.seek_to(at);
            }
        }
        "OpenUri" => {
            if let Some(u) = args.try_child_value(0).and_then(|v| v.get::<String>()) {
                // addresses, not mpv's own protocols
                if ["file://", "http://", "https://"].iter().any(|s| u.starts_with(s)) {
                    p.open(&[u]);
                }
            }
        }
        _ => {}
    }
}

fn changes(p: &Player) -> glib::Variant {
    let all: HashMap<&str, glib::Variant> = ["PlaybackStatus", "Metadata", "CanGoNext", "CanGoPrevious", "CanPlay", "CanPause", "CanSeek"].into_iter().map(|k| (k, property(p, k))).collect();
    (PLAYER, all, Vec::<String>::new()).to_variant()
}

pub fn start(bus: &gio::DBusConnection, player: &Rc<Player>, raise: impl Fn() + 'static, quit: impl Fn() + 'static) {
    let Ok(node) = gio::DBusNodeInfo::for_xml(XML) else { return };
    let (raise, quit): (Rc<dyn Fn()>, Rc<dyn Fn()>) = (Rc::new(raise), Rc::new(quit));
    for name in [ROOT, PLAYER] {
        let Some(info) = node.lookup_interface(name) else { continue };
        let me: Weak<Player> = Rc::downgrade(player);
        let (get, set) = (me.clone(), me.clone());
        let (raise, quit) = (raise.clone(), quit.clone());
        let done = bus.register_object(PATH, &info)
            .method_call(move |_, _, _, _, method, args, reply| {
                match (method, me.upgrade()) {
                    ("Raise", _) => raise(),
                    ("Quit", _) => quit(),
                    (m, Some(p)) => call(&p, m, &args),
                    _ => {}
                }
                reply.return_value(None);
            })
            .property(move |_, _, _, _, name| get.upgrade().map_or_else(|| false.to_variant(), |p| property(&p, name)))
            .set_property(move |_, _, _, _, name, v| {
                let (Some(p), Some(v)) = (set.upgrade(), v.get::<f64>()) else { return false };
                match name {
                    "Volume" => p.mpv.set("volume", &format!("{:.0}", v.clamp(0.0, 1.0) * 100.0)),
                    "Rate" if v > 0.0 => p.mpv.set("speed", &format!("{}", v.clamp(0.25, 4.0))),
                    _ => return false,
                }
                true
            })
            .build();
        if let Err(e) = done {
            return eprintln!("splash-media: media controls: {e}");
        }
    }
    let (b, me) = (bus.clone(), Rc::downgrade(player));
    let last = std::cell::RefCell::new(None);
    player.follow(move |n| {
        if last.borrow().as_ref() == Some(n) {
            return;
        }
        last.replace(Some(n.clone()));
        if let Some(p) = me.upgrade() {
            let _ = b.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&changes(&p)));
        }
    });
    let b = bus.clone();
    player.on_seek(move |at| {
        let _ = b.emit_signal(None, PATH, PLAYER, "Seeked", Some(&(micro(at),).to_variant()));
    });
    // owned for as long as the app runs
    gio::bus_own_name_on_connection(bus, "org.mpris.MediaPlayer2.splashmedia", gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {});
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells() {
        assert!(gio::DBusNodeInfo::for_xml(XML).is_ok());
        let n = Now { uri: "file:///a".into(), title: "T".into(), artist: "A".into(), duration: 61.0, playing: true, ..Default::default() };
        let m: HashMap<String, glib::Variant> = metadata(&n).get().unwrap();
        assert_eq!(m["mpris:length"].get::<i64>(), Some(61_000_000));
        assert_eq!(m["xesam:artist"].get::<Vec<String>>(), Some(vec!["A".to_string()]));
        assert_eq!((status(&n), status(&Now::default())), ("Playing", "Stopped"));
        assert_eq!(metadata(&Now::default()).n_children(), 1);
    }
}
