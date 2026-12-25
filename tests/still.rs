//! The text of a video that is paused.

mod common;
use common::*;
use gtk::subclass::prelude::ObjectSubclassIsExt;

const NONE: gdk::ModifierType = gdk::ModifierType::empty();
const CTRL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;

fn main() {
    std::env::set_var("GDK_DEBUG", "no-portals");
    let s = stage();
    // a reader that always says the same, and writes down what it is asked
    let reader = s.home.join("ocr");
    let (asked, times) = (s.home.join("asked"), s.home.join("times"));
    let line = |t: &str, y: u32| {
        let n = t.len() as f64;
        let at: Vec<f64> = (0..t.len()).map(|i| (i as f64 + 0.5) / n).collect();
        format!(r#"{{"quad": [[100, {y}], [500, {y}], [500, {0}], [100, {0}]], "text": "{t}", "at": {at:?}, "sure": 1}}"#, y + 40)
    };
    std::fs::write(s.home.join("says.json"), format!(r#"{{"width": 640, "height": 360, "lines": [{}, {}]}}"#, line("two words", 100), line("and more", 150))).unwrap();
    std::fs::write(&reader, format!("#!/bin/sh\nhead -c 200 | head -5 > {}\ncat > /dev/null\necho >> {}\nsleep 0.3\ncat {}/says.json\n", asked.display(), times.display(), s.home.display())).unwrap();
    std::fs::set_permissions(&reader, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::env::set_var("SPLASH_OCR", &reader);
    let read = || std::fs::read(&times).map_or(0, |t| t.len());
    let wm = s.manager();
    let w = s.window();
    let (p, c) = (w.player.clone(), w.player.still.canvas.clone());
    let known = || c.is_visible() && c.said().is_some();
    let click = |n: i32, (x, y): (f64, f64)| {
        p.still.pressed(x, y);
        p.still.clicked(n, x, y);
    };
    let clip = || {
        let t: Rc<RefCell<Option<String>>> = Rc::default();
        let to = t.clone();
        p.area.clipboard().read_text_async(gio::Cancellable::NONE, move |r| drop(to.replace(r.ok().flatten().map(Into::into))));
        until("the clipboard", || t.borrow().is_some());
        let t = t.take();
        t.unwrap()
    };

    let film = gio::File::for_path(&s.film);
    w.open_files(&[film.clone()]);
    until("it plays", || p.position.get() > 0.3);
    settle(600);
    // while it plays nothing is read
    assert!(!asked.exists() && !c.is_visible());
    p.toggle();
    until("it is read", known);
    assert!(std::fs::read_to_string(&asked).unwrap().starts_with("P7\nWIDTH 640\nHEIGHT 360\nDEPTH 4\n"));
    assert!(!p.still.bar.is_visible() && c.selected().is_none());
    // the text lies on the picture, and only there it takes the pointer
    let there = |x: f64, y: f64| c.on_screen([x, y]);
    let (top, low) = (there(0.0, 0.0), there(640.0, 360.0));
    let k = (p.area.width() as f64 / 640.0).min(p.area.height() as f64 / 360.0);
    assert!(((low.0 - top.0) - 640.0 * k).abs() < 1.0 && ((low.1 - top.1) - 360.0 * k).abs() < 1.0, "{top:?} {low:?}");
    let on = there(300.0, 120.0);
    let beside = there(300.0, 250.0);
    assert!(c.contains(on.0, on.1) && !c.contains(beside.0, beside.1));
    // a drag from the second word to the next line
    let (from, to) = (there(100.0 + 400.0 / 9.0 * 4.1, 120.0), there(245.0, 170.0));
    p.still.pressed(from.0, from.1);
    c.drag_to(from, to);
    p.still.select(c.selected());
    settle(300);
    shot(&w.window, "video-text-selected");
    assert!(p.still.bar.is_visible() && c.contains(beside.0, beside.1));
    assert!(press(&p.page, gdk::Key::c, CTRL));
    assert_eq!(clip(), "words\nand");
    // beside it: the selection goes, and the video stays where it is
    click(1, beside);
    settle(700);
    assert!(c.selected().is_none() && !p.now.borrow().playing);
    click(2, there(120.0, 120.0));
    assert_eq!(c.said().unwrap().text((0, 0), (0, 3)), "two");
    assert_eq!(c.selected(), Some(((0, 0), (0, 3))));
    assert!(press(&p.page, gdk::Key::Escape, NONE));
    assert!(c.selected().is_none() && !p.still.bar.is_visible());
    assert!(press(&p.page, gdk::Key::a, CTRL));
    assert!(press(&p.page, gdk::Key::c, CTRL));
    assert_eq!(clip(), "two words\nand more");
    assert!(p.still.leave());

    // another moment is read too, one that was read before is not
    let at = p.mpv.number("time-pos");
    let before = read();
    p.seek_to(20.0);
    until("the other moment", || (p.mpv.number("time-pos") - 20.0).abs() < 0.2 && known() && read() == before + 1);
    let other = p.mpv.number("time-pos");
    p.seek_to(at);
    until("back", || p.mpv.number("time-pos") == at && known());
    settle(700);
    assert_eq!(read(), before + 1);
    // the words are with the film, for a search
    if let Some(words) = splash_ocr_client::words(&s.film) {
        assert_eq!(words, [(Some((at * 1000.0).round() / 1000.0), "two words\nand more".to_string())], "{other}");
    }
    // a translation, and the menus: of what is selected, and of that
    let labels = |at: (f64, f64)| {
        let m = c.menu_at(at.0, at.1);
        let sections = (0..m.n_items()).filter_map(|i| m.item_link(i, gio::MENU_LINK_SECTION));
        sections.flat_map(|s| (0..s.n_items()).map(move |i| s.item_attribute_value(i, "action", None).unwrap().get::<String>().unwrap())).collect::<Vec<_>>()
    };
    assert!(labels(on).is_empty());
    p.still.select_all();
    assert_eq!(labels(on), ["text.copy", "text.search", "text.translate"]);
    let t = c.said().unwrap();
    let blocks = t.blocks((0, 0), (1, 8));
    let colours = t.colours(640, 360, &[40, 90, 40, 255].repeat(640 * 360));
    let long = "a translation that is much longer than what was there before it";
    c.put(blocks.into_iter().map(|b| (b, long.to_string())).collect(), &colours, false);
    assert!(c.selected().is_none());
    assert_eq!(labels(on), ["text.copy-translation", "text.original"]);
    assert_eq!(c.pointed().as_deref(), Some(long));
    settle(200);
    shot(&w.window, "video-translated");
    // the right button opens it, and nothing of it stays
    let press = c.observe_controllers().iter::<glib::Object>().flatten().filter_map(|g| g.downcast::<gtk::GestureClick>().ok()).find(|g| g.button() == 3).unwrap();
    p.still.select_all();
    press.emit_by_name::<()>("pressed", &[&1, &on.0, &on.1]);
    until("the menu", || c.first_child().is_some_and(|m| m.is::<gtk::PopoverMenu>() && m.is_mapped()));
    settle(400);
    let menu = c.first_child().and_downcast::<gtk::PopoverMenu>().unwrap();
    assert!(menu.width() > 100 && menu.height() > 100, "{} {}", menu.width(), menu.height());
    shot(&w.window, "video-text-menu");
    menu.popdown();
    until("it is gone", || c.first_child().is_none());
    p.still.select(None);
    c.activate_action("text.copy-translation", None).unwrap();
    assert_eq!(clip(), long);
    c.activate_action("text.original", None).unwrap();
    assert!(labels(on).is_empty() && c.imp().laid.borrow().is_empty());
    // one click on text plays on, and the text is gone
    click(1, there(120.0, 120.0));
    until("it plays on", || p.now.borrow().playing);
    assert!(!c.is_visible() && c.imp().glass.get().is_none());
    // paused and out of sight: not read
    let before = read();
    w.show_home();
    settle(300);
    p.seek_to(40.0);
    settle(300);
    p.mpv.set("pause", "yes");
    settle(1200);
    assert_eq!(read(), before);
    // one that is held upright, and one with wide pixels
    for (name, how, size) in [("turned", "-display_rotation 90", (360, 640)), ("wide", "", (1280, 360))] {
        let f = s.home.join(format!("{name}.mp4"));
        let set = if name == "wide" { "-vf setsar=2/1 -c:v mpeg4" } else { "-c copy" };
        let plain = s.home.join("plain.mp4");
        ffmpeg("-f lavfi -i testsrc2=s=640x360:r=25:d=20 -c:v mpeg4", &plain);
        ffmpeg(&format!("{how} -i {} {set}", plain.display()), &f);
        w.open_files(&[gio::File::for_path(&f)]);
        until("the other film", || p.now.borrow().uri.contains(name) && p.now.borrow().playing && p.position.get() > 0.2);
        std::fs::remove_file(&asked).unwrap();
        p.toggle();
        until("it is read", known);
        let head = std::fs::read_to_string(&asked).unwrap();
        assert!(head.starts_with(&format!("P7\nWIDTH {}\nHEIGHT {}\n", size.0, size.1)), "{name}: {head}");
        assert_eq!(c.size(), (size.0 as f64, size.1 as f64));
        shot(&w.window, &format!("video-text-{name}"));
    }
    p.stop();
    until("nothing plays", || !p.playing_something());
    assert!(!c.is_visible());
    drop(wm);
    s.end();
}
