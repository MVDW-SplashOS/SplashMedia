//! An object of a picture that comes off it: held, copied, saved, looked up.
//! LIFT_PICTURE="FILE X Y" takes that picture and the real splash-cut;
//! "FILE X Y A B" draws a line around that place, so wide and so high.

mod common;
use common::*;

const NONE: gdk::ModifierType = gdk::ModifierType::empty();
const CTRL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;

fn main() {
    std::env::set_var("GDK_DEBUG", "no-portals");
    let s = stage();
    let bin = s.home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = |name: &str, text: String| {
        let f = bin.join(name);
        std::fs::write(&f, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        f
    };
    let home = s.home.display();
    let run = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap()).join("splash-media");
    let real = std::env::var("LIFT_PICTURE").ok();
    std::env::set_var("SPLASH_OCR", bin.join("none"));
    // one that finds a thing of 400 by 300 at 200, 100, but nothing on the
    // left, and that says when it was started and asked
    if real.is_none() {
        let picture = format!("P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n", 1600, 1000).len() + 1600 * 1000 * 4;
        std::env::set_var("SPLASH_CUT", script("cut", format!(r#"head -c {picture} > {home}/picture.pam; head -4 {home}/picture.pam >> {home}/looked
thing() {{ echo "object 200 100 400 300 $1"; head -c 120000 /dev/zero | tr '\000' "\\$2"; }}
while read -r x y; do echo "$x $y" >> {home}/asked
case "$x $y" in around*' 1300.0,'*) sleep 0.4; echo nothing; continue;; around*) sleep 0.4; thing last 377; continue;; esac
case $x in ?.*|??.*) echo nothing;; *) thing more 200; sleep 0.8; thing last 377;; esac; done"#)));
    }
    let surf = script("surf", format!("printf '%s' \"$1\" > {home}/surf.part; mv {home}/surf.part {home}/surf-asked"));
    let apps = s.home.join(".data/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("com.splashos.Surf.desktop"), format!("[Desktop Entry]\nType=Application\nName=Surf\nExec={} %U\nMimeType=x-scheme-handler/https;\n", surf.display())).unwrap();
    std::fs::create_dir_all(s.home.join(".config")).unwrap();
    std::fs::write(s.home.join(".config/mimeapps.list"), "[Default Applications]\nx-scheme-handler/https=com.splashos.Surf.desktop\n").unwrap();
    let kwin = s.manager();
    let w = s.window();
    let v = w.viewer.clone();
    let lines = |f: &str| std::fs::read_to_string(s.home.join(f)).unwrap_or_default().lines().count();
    let says_it = |t: &str| says(w.window.upcast_ref(), t);
    let up = || v.canvas.lifted().is_some();

    if let Some(real) = real {
        let words: Vec<&str> = real.split(' ').collect();
        w.view(vec![words[0].into()], 0);
        until("the picture", || v.canvas.size().0 > 0.0);
        settle(300);
        let n = |i: usize| words[i].parse::<f64>().unwrap();
        if words.len() > 4 {
            let drag = |signal: &str, x: f64, y: f64| touch::<gtk::GestureDrag>(&v.canvas, signal, &[&x, &y]);
            let at = |i: i32| (i as f64 / 60.0 * std::f64::consts::TAU).sin_cos();
            let at = |i: i32| v.canvas.on_screen([n(1) + n(3) * at(i).1, n(2) + n(4) * at(i).0]);
            let from = at(0);
            drag("drag-begin", from.0, from.1);
            for i in 1..=57 {
                drag("drag-update", at(i).0 - from.0, at(i).1 - from.1);
                settle(15);
            }
            shot(&w.window, "ring");
            let begin = Instant::now();
            drag("drag-end", at(57).0 - from.0, at(57).1 - from.1);
            until("what is in it", up);
            println!("off after {:?}", begin.elapsed());
            settle(2500);
            shot(&w.window, "ringed");
            return s.end();
        }
        let at = v.canvas.on_screen([n(1), n(2)]);
        let begin = Instant::now();
        v.hold(at.0, at.1);
        until("the object", up);
        println!("lifted after {:?}", begin.elapsed());
        settle(1500);
        shot(&w.window, "lifted");
        v.put_back();
        let begin = Instant::now();
        v.hold(at.0, at.1);
        until("the object again", up);
        println!("and again after {:?}", begin.elapsed());
        settle(1500);
        return s.end();
    }

    let trip = s.shots.join("Trip");
    let picture = trip.join("a 2.png");
    w.view(vec![picture.clone(), trip.join("a 1.jpg")], 0);
    until("the picture", || v.canvas.size() == (1600.0, 1000.0));
    settle(200);
    let there = |x: f64, y: f64| v.canvas.on_screen([x, y]);
    let long = |signal: &str, p: Option<(f64, f64)>| match p {
        Some((x, y)) => touch::<gtk::GestureLongPress>(&v.canvas, signal, &[&x, &y]),
        None => touch::<gtk::GestureLongPress>(&v.canvas, signal, &[]),
    };
    let drag = |signal: &str, (x, y): (f64, f64)| touch::<gtk::GestureDrag>(&v.canvas, signal, &[&x, &y]);
    let hold = |p: (f64, f64)| assert_eq!(long("pressed", Some(p)), 1);
    let thing = there(300.0, 200.0);

    // a click starts nothing
    let nothing: Option<gdk::EventSequence> = None;
    touch::<gtk::GestureLongPress>(&v.canvas, "begin", &[&nothing]);
    settle(60);
    long("cancelled", None);
    settle(400);
    assert_eq!(lines("looked"), 0);
    // held for a moment: it is looked at already, before it is asked
    touch::<gtk::GestureLongPress>(&v.canvas, "begin", &[&nothing]);
    until("it is looked at", || lines("looked") == 4);
    assert!(!up() && lines("asked") == 0);
    hold(thing);
    until("it comes off", up);
    assert!(v.lift_bar.is_visible());
    let l = v.canvas.lifted().unwrap();
    assert_eq!((l.at, l.texture.width()), ((200.0, 100.0, 400.0, 300.0), 400));
    // sharper, in its place; and as a file for a drag
    let edge = || v.canvas.lifted().unwrap().texture;
    until("its file", || run.join("a 2 Cut-out.png").exists());
    assert!(edge() != l.texture);
    let shown = gdk::Texture::from_filename(run.join("a 2 Cut-out.png")).unwrap();
    assert_eq!((shown.width(), shown.height()), (400, 300));
    settle(300);
    shot(&w.window, "object");

    // the menu there, and none beside it
    assert_eq!((v.canvas.menu_at(thing.0, thing.1).n_items(), v.canvas.menu_at(there(900.0, 700.0).0, thing.1).n_items()), (3, 0));
    // Ctrl+C is the object, and it goes back
    assert!(press(&v.page, gdk::Key::c, CTRL));
    until("copied", || says_it("Cut-out Copied"));
    assert!(!up() && !v.lift_bar.is_visible());
    let got: Rc<RefCell<Option<gdk::Texture>>> = Rc::default();
    let g = got.clone();
    v.page.clipboard().read_texture_async(gio::Cancellable::NONE, move |t| {
        g.replace(t.unwrap());
    });
    until("the clipboard", || got.borrow().is_some());
    assert_eq!(got.borrow().as_ref().unwrap().width(), 400);

    // again, without looking at it again; Escape puts it back, the picture stays
    hold(thing);
    until("it comes off again", up);
    assert_eq!((lines("looked"), lines("asked")), (4, 2));
    assert!(press(&v.page, gdk::Key::Escape, NONE));
    assert!(!up() && w.pages.visible_child_name().unwrap() == "viewer");
    settle(1300);
    assert!(!up(), "the sharper one came after it");
    // nothing there; beside the picture
    hold(there(20.0, 20.0));
    until("it is asked", || lines("asked") == 3);
    settle(200);
    assert!(!up());
    hold(there(-50.0, 100.0));
    settle(100);
    assert_eq!(lines("asked"), 3);
    // moved on before it came: no object
    hold(thing);
    drag("drag-update", (40.0, 0.0));
    settle(1300);
    assert!(!up());
    drag("drag-end", (40.0, 0.0));
    // a press beside it puts it back, one on it does not
    hold(thing);
    until("it is there", up);
    drag("drag-begin", thing);
    drag("drag-end", (0.0, 0.0));
    assert!(up());
    let beside = there(900.0, 700.0);
    drag("drag-begin", beside);
    drag("drag-end", (0.0, 0.0));
    assert!(!up());

    // a line around it, right away: it is looked at while it is drawn
    let line = || v.canvas.ring().len();
    let around = |from: (f64, f64), all: &[(f64, f64)]| {
        for p in all {
            drag("drag-update", (p.0 - from.0, p.1 - from.1));
        }
        *all.last().unwrap()
    };
    let round = |x: f64, y: f64, r: f64, part: f64| (0..=40).map(|i| (i as f64 / 40.0 * part * std::f64::consts::TAU).sin_cos()).map(|(s, c)| there(x + r * c, y + r * s)).collect::<Vec<_>>();
    let draw = |all: &[(f64, f64)]| {
        drag("drag-begin", all[0]);
        let end = around(all[0], &all[1..]);
        assert!(line() > 20, "a line is there");
        drag("drag-end", (end.0 - all[0].0, end.1 - all[0].1));
    };
    let asked = lines("asked");
    draw(&round(500.0, 400.0, 300.0, 0.95));
    assert!(line() > 20 && !up(), "it stays until it comes off");
    shot(&w.window, "ring");
    until("what is in it comes off", up);
    assert_eq!((line(), lines("asked")), (0, asked + 1));
    let last = || std::fs::read_to_string(s.home.join("asked")).unwrap().lines().last().unwrap().to_string();
    assert!(last().starts_with("around 800.0,400.0 "), "{}", last());
    // most of a line is none, nor is one that was taken away
    v.put_back();
    draw(&round(500.0, 400.0, 300.0, 0.5));
    assert!(line() == 0 && lines("asked") == asked + 1);
    let all = round(500.0, 400.0, 300.0, 1.0);
    drag("drag-begin", all[0]);
    around(all[0], &all[1..]);
    touch::<gtk::GestureDrag>(&v.canvas, "cancel", &[&nothing]);
    drag("drag-end", (0.0, 0.0));
    assert!(line() == 0 && lines("asked") == asked + 1);
    // where there is nothing, the line goes
    draw(&round(1200.0, 600.0, 100.0, 1.0));
    until("the line goes", || line() == 0);
    assert!(!up() && lines("asked") == asked + 2);
    // Escape while it is being cut
    draw(&round(500.0, 400.0, 300.0, 1.0));
    assert!(press(&v.page, gdk::Key::Escape, NONE));
    assert!(line() == 0 && w.pages.visible_child_name().unwrap() == "viewer");
    settle(900);
    assert!(!up());
    // held until it came off, and then around: the bend tells
    let all = round(500.0, 400.0, 300.0, 1.0);
    drag("drag-begin", all[0]);
    hold(all[0]);
    until("something else", up);
    settle(1000);
    drag("drag-update", (all[1].0 - all[0].0, all[1].1 - all[0].1));
    assert!(up() && line() == 0, "not known yet");
    around(all[0], &all[2..]);
    assert!(!up() && line() > 30);
    drag("drag-end", (0.0, 0.0));
    until("what is in it", up);
    assert!(last().starts_with("around 800.0,400.0 "));
    v.put_back();
    // from close by a drag moves the picture; held first, it draws
    v.zoom(3.0, (0.0, 0.0));
    let (was, middle) = (there(500.0, 400.0), (v.canvas.width() as f64 / 2.0, v.canvas.height() as f64 / 2.0));
    drag("drag-begin", middle);
    drag("drag-update", (30.0, 20.0));
    drag("drag-end", (30.0, 20.0));
    assert!(line() == 0 && (there(500.0, 400.0).0 - was.0 - 30.0).abs() < 0.1);
    let was = there(500.0, 400.0);
    drag("drag-begin", middle);
    hold(middle);
    drag("drag-update", (30.0, 20.0));
    assert!(line() == 2 && there(500.0, 400.0) == was);
    drag("drag-end", (30.0, 20.0));
    assert_eq!(line(), 0);
    settle(1300);
    assert!(!up());
    v.canvas.fit();

    // saved
    hold(thing);
    until("there to save", up);
    settle(300);
    let to = s.home.join("saved.png");
    v.save_to(v.canvas.lifted().unwrap(), gio::File::for_path(s.home.join("no/such/folder.png")));
    settle(400);
    assert!(up() && !to.exists());
    v.save_to(v.canvas.lifted().unwrap(), gio::File::for_path(&to));
    until("saved", || says_it("Cut-out Saved"));
    assert!(!up());
    assert_eq!(gdk::Texture::from_filename(&to).unwrap().width(), 400);
    assert!(Command::new("pngcheck").arg(&to).status().map_or(true, |s| s.success()));

    // looked up: the browser gets a page only this user can read
    hold(thing);
    until("there to look up", up);
    settle(300);
    let b = every::<gtk::Button>(&v.lift_bar).into_iter().find(|b| b.label().is_some_and(|l| l == "Look Up Online")).unwrap();
    b.emit_clicked();
    let asked = || std::fs::read_to_string(s.home.join("surf-asked")).unwrap_or_default();
    until("the browser", || asked().contains("look-up-"));
    let page = gio::File::for_uri(&if asked().starts_with('/') { format!("file://{}", asked()) } else { asked() }).path().unwrap();
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&page.metadata().unwrap().permissions()) & 0o777, 0o600);
    assert!(std::fs::read_to_string(&page).unwrap().contains("https://lens.google.com/v3/upload"));
    until("it went back", || !up());

    // turned: it is looked at again, as it is held now
    assert!(press(&v.page, gdk::Key::r, NONE));
    std::fs::remove_file(s.home.join("looked")).unwrap();
    hold((v.canvas.width() as f64 / 2.0, v.canvas.height() as f64 / 2.0));
    until("it is looked at again", || lines("looked") == 4);
    assert!(std::fs::read_to_string(s.home.join("looked")).unwrap().contains("WIDTH 1000"));
    until("it is there turned", up);
    // another picture
    assert!(press(&v.page, gdk::Key::Right, NONE));
    assert!(!up() && !v.lift_bar.is_visible());
    // a program that fails: nobody hears of it
    std::env::set_var("SPLASH_CUT", script("cut-fails", "exit 1".into()));
    until("the other one", || v.canvas.size().0 > 0.0);
    hold((v.canvas.width() as f64 / 2.0, v.canvas.height() as f64 / 2.0));
    settle(400);
    assert!(!up());
    if let Some(mut k) = kwin {
        let _ = k.kill();
        let _ = k.wait();
    }
    drop((v, w));
    s.end();
    println!("lift: all passed");
}
