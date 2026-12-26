//! A translation in the place of the text of a picture, on the picture itself.
//! It is made on this computer (SplashKit's splash-translate, with the
//! languages of the Translate app); only a language is downloaded, once.

use crate::text::Text;
use crate::viewer::Canvas;
use adw::subclass::prelude::*;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk, pango};
use splash_ocr_client::{flow, pieces, Block, Colour, Colours, Quad};
use splash_translate::{langs, Translator};
use std::future::Future;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;

/// Width, height, and 4 bytes a pixel, red first.
pub type Pixels = (usize, usize, Vec<u8>);

/// One paragraph, in the pixels of the picture.
pub struct Laid {
    pub text: String,
    /// the lines of the picture it is over
    lines: Vec<usize>,
    papers: Vec<Paper>,
    rows: Vec<Row>,
}

/// What is behind a line, over the old letters.
struct Paper {
    quad: Quad,
    /// from the beginning of the slot, in pixels: above, and below
    stops: Vec<(f64, [Colour; 2])>,
}

struct Row {
    quad: Quad,
    at: (f32, f32),
    narrow: f32,
    ink: Colour,
    layout: pango::Layout,
}

fn away(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1]).max(0.01)
}

fn rgba(c: Colour) -> gdk::RGBA {
    gdk::RGBA::new(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0)
}

/// From the corner of a line, along it and down, to the picture. (Not as a
/// matrix: GSK takes any for one with depth.)
fn along(q: &Quad) -> gsk::Transform {
    let (x, y) = ([q[1][0] - q[0][0], q[1][1] - q[0][1]], [q[3][0] - q[0][0], q[3][1] - q[0][1]]);
    let t = gsk::Transform::new().translate(&graphene::Point::new(q[0][0] as f32, q[0][1] as f32)).rotate(x[1].atan2(x[0]).to_degrees() as f32);
    // (the picture is mirrored)
    if x[0] * y[1] - x[1] * y[0] < 0.0 { t.scale(1.0, -1.0) } else { t }
}

fn lay(c: &Canvas, text: &Text, block: Block, colours: &[Colours], new: String, back: bool) -> Laid {
    let papers = block.slots.iter().map(|s| {
        let l = away(text.lines[s.line].quad[0], text.lines[s.line].quad[1]);
        let paper = &colours[s.line].paper;
        let at = |i: usize| ((i as f64 + 0.5) / paper.len() as f64 - s.from) * l;
        Paper { quad: s.quad, stops: paper.iter().enumerate().map(|(i, p)| (at(i), *p)).collect() }
    });
    let font = |size: f64| {
        let mut f = pango::FontDescription::from_string("Sans Medium");
        f.set_absolute_size(size * pango::SCALE as f64);
        f
    };
    // (letters on whole pixels would be wider when they are small)
    let context = c.create_pango_context();
    context.set_round_glyph_positions(false);
    let layout = |t: &str, size: f64| {
        let l = pango::Layout::new(&context);
        l.set_text(t);
        l.set_font_description(Some(&font(size)));
        l
    };
    let words = pieces(&new);
    let wide = |t: &str| {
        let l = layout(t, 100.0);
        l.size().0 as f64 / pango::SCALE as f64 / 100.0
    };
    let widths: Vec<f64> = words.iter().map(|w| wide(&w.0)).collect();
    let slots: Vec<(f64, f64)> = block.rows.iter().map(|q| (away(q[0], q[1]), away(q[0], q[3]))).collect();
    let (size, rows) = flow(&words, &widths, wide("\u{a0}"), &slots);
    let ink = colours[block.slots[0].line].ink;
    let rows = rows.into_iter().map(|r| {
        let last = r.pieces.end - 1;
        let said: String = r.pieces.map(|i| words[i].0.clone() + if words[i].1 && i < last { " " } else { "" }).collect();
        let layout = layout(&said, size);
        let ((w, h), (tw, th)) = (slots[r.slot], layout.size());
        let (tw, th) = (tw as f64 / pango::SCALE as f64, th as f64 / pango::SCALE as f64);
        // never out of its place
        let narrow = (w / tw.max(0.01)).min(1.0);
        let tw = tw * narrow;
        let x = if slots.len() == 1 { (w - tw) / 2.0 } else if back { w - tw } else { 0.0 };
        let high = h / r.at.1 as f64;
        Row { quad: block.rows[r.slot], at: (x as f32, (high * r.at.0 as f64 + (high - th) / 2.0) as f32), narrow: narrow as f32, ink, layout }
    });
    Laid { rows: rows.collect(), papers: papers.collect(), lines: block.slots.iter().map(|s| s.line).collect(), text: new }
}

impl Paper {
    fn paint(&self, s: &gtk::Snapshot) {
        let (w, h) = (away(self.quad[0], self.quad[1]) as f32, away(self.quad[0], self.quad[3]) as f32);
        let (dx, dy) = (h * 0.1, h * 0.06);
        let r = graphene::Rect::new(-dx, -dy, w + 2.0 * dx, h + 2.0 * dy);
        let (from, to) = (graphene::Point::new(-dx, 0.0), graphene::Point::new(w + dx, 0.0));
        let fill = |side: usize| {
            let mut stops: Vec<gsk::ColorStop> = self.stops.iter().map(|(x, c)| gsk::ColorStop::new(((*x as f32 + dx) / r.width()).clamp(0.0, 1.0), rgba(c[side]))).collect();
            if stops.len() == 1 {
                stops.push(gsk::ColorStop::new(1.0, rgba(self.stops[0].1[side])));
            }
            s.append_linear_gradient(&r, &from, &to, &stops);
        };
        s.save();
        s.transform(Some(&along(&self.quad)));
        s.push_rounded_clip(&gsk::RoundedRect::from_rect(r, h * 0.12));
        // as it is above the line, and more and more as it is below
        fill(0);
        s.push_mask(gsk::MaskMode::Alpha);
        let black = gdk::RGBA::BLACK;
        s.append_linear_gradient(&r, &graphene::Point::new(0.0, -dy), &graphene::Point::new(0.0, h + dy), &[gsk::ColorStop::new(0.0, black.with_alpha(0.0)), gsk::ColorStop::new(1.0, black)]);
        s.pop();
        fill(1);
        s.pop();
        s.pop();
        s.restore();
    }
}

impl Laid {
    /// In pixels of the picture.
    pub fn paint(&self, s: &gtk::Snapshot) {
        self.papers.iter().for_each(|p| p.paint(s));
        for r in &self.rows {
            s.save();
            s.transform(Some(&along(&r.quad)));
            s.translate(&graphene::Point::new(r.at.0, r.at.1));
            s.scale(r.narrow, 1.0);
            s.append_layout(&r.layout, &rgba(r.ink));
            s.restore();
        }
    }

    pub fn is_over(&self, line: usize) -> bool {
        self.lines.contains(&line)
    }
}

fn translator() -> &'static Translator {
    static ONE: OnceLock<Translator> = OnceLock::new();
    ONE.get_or_init(Translator::default)
}

/// What a text is written in, when that is certain.
fn language(text: &str) -> Option<&'static str> {
    let many = whatlang::detect(text).filter(|i| i.is_reliable()).and_then(|_| langs::guess(text, &[]));
    many.or_else(|| splash_ocr_client::language(text))
}

/// From which language to which, or why not. For a thread.
fn way(text: &str, all: &str, own: &'static str) -> Result<(&'static str, &'static str), String> {
    // (a dot, a time)
    if !text.chars().any(char::is_alphabetic) {
        return Err("There are no words to translate in this".into());
    }
    let from = language(text).or_else(|| language(all)).ok_or("It is not clear what language this is. Selecting more of the text can help.")?;
    if from == own {
        return Err(format!("This is {} already", langs::name(own)));
    }
    let shelf = &translator().shelf;
    if !shelf.can(from, own) {
        let _ = shelf.refresh(false);
    }
    if shelf.can(from, own) { Ok((from, own)) } else { Err(format!("{} cannot be translated to {} yet", langs::name(from), langs::name(own))) }
}

fn own() -> &'static str {
    glib::language_names().iter().find_map(|l| langs::of_locale(l)).unwrap_or("en")
}

async fn thread<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    gio::spawn_blocking(f).await.unwrap_or_else(|_| Err("Translating failed".into()))
}

/// Translates what is selected, in its place. `say` tells the user something,
/// `done` is called when nothing is selected any longer.
pub fn translate(c: &Canvas, pixels: impl Future<Output = Option<Pixels>> + 'static, say: Rc<dyn Fn(&str)>, done: Rc<dyn Fn()>) {
    let (Some((a, b)), Some(text)) = (c.selected(), c.said()) else { return };
    if c.imp().busy.get() {
        return;
    }
    let blocks = text.blocks(a, b);
    let texts: Vec<String> = blocks.iter().map(|b| b.text.clone()).collect();
    let all = text.all().map(|(a, b)| text.text(a, b)).unwrap_or_default();
    let (turn, me) = (c.imp().shown_text.get(), c.downgrade());
    c.set_busy(true);
    glib::spawn_future_local(async move {
        let current = || me.upgrade().filter(|c| c.imp().shown_text.get() == turn);
        let r: Result<(), String> = async {
            let (words, own) = (texts.join("\n"), own());
            let (from, to) = thread(move || way(&words, &all, own)).await?;
            let missing = translator().shelf.missing(from, to);
            if !missing.is_empty() {
                say(&format!("Downloading {}…", langs::name(if from == "en" { to } else { from })));
                thread(move || translator().shelf.get(&missing, &mut |_| (), &AtomicBool::new(false))).await?;
            }
            let old = texts.clone();
            let new = thread(move || texts.iter().map(|t| translator().translate(from, to, t)).collect::<Result<Vec<_>, _>>()).await?;
            let Some(pixels) = pixels.await else { return Ok(()) };
            let t = text.clone();
            let colours = thread(move || Ok(t.colours(pixels.0, pixels.1, &pixels.2))).await?;
            let Some(c) = current() else { return Ok(()) };
            // (a number, a name: nothing to put over it)
            let changed = blocks.into_iter().zip(new).zip(old).filter(|((_, n), o)| !n.trim().is_empty() && n != o);
            c.put(changed.map(|(b, _)| b).collect(), &colours, langs::leftwards(to));
            done();
            Ok(())
        }
        .await;
        if let Some(c) = current() {
            c.set_busy(false);
            if let Err(e) = r {
                say(&e);
            }
        }
    });
}

/// The menu of the text in a picture: what is selected, and a translation
/// that is there. `on`: copy, search and translate.
pub fn menu(c: &Canvas, on: [Rc<dyn Fn()>; 3], say: Rc<dyn Fn(&str)>) {
    let group = gio::SimpleActionGroup::new();
    let add = |name: &str, f: Rc<dyn Fn()>| {
        let a = gio::SimpleAction::new(name, None);
        a.connect_activate(move |_, _| f());
        group.add_action(&a);
    };
    let [copy, search, translate] = on;
    add("copy", copy);
    add("search", search);
    add("translate", translate);
    let me = c.downgrade();
    add("copy-translation", Rc::new(move || {
        if let Some(c) = me.upgrade() {
            c.clipboard().set_text(&c.pointed().unwrap_or_default());
            say("Text Copied");
        }
    }));
    let me = c.downgrade();
    add("original", Rc::new(move || {
        if let Some(c) = me.upgrade() {
            c.show_original();
        }
    }));
    c.insert_action_group("text", Some(&group));
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    let me = c.downgrade();
    click.connect_pressed(move |g, _, x, y| {
        let Some(c) = me.upgrade() else { return };
        let model = c.menu_at(x, y);
        if model.n_items() == 0 {
            return;
        }
        g.set_state(gtk::EventSequenceState::Claimed);
        let p = gtk::PopoverMenu::from_model(Some(&model));
        p.set_has_arrow(false);
        p.set_halign(gtk::Align::Start);
        p.set_parent(&c);
        p.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        // (after the action of the item)
        p.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        p.popup();
    });
    c.add_controller(click);
}

impl Canvas {
    fn set_busy(&self, on: bool) {
        self.imp().busy.set(on);
        self.queue_draw();
    }

    /// New text over the paragraphs, in place of what was over them. `back`:
    /// from right to left.
    pub fn put(&self, new: Vec<(Block, String)>, colours: &[Colours], back: bool) {
        let (i, Some(text)) = (self.imp(), self.said()) else { return };
        let new: Vec<Laid> = new.into_iter().map(|(b, n)| lay(self, &text, b, colours, n, back)).collect();
        i.laid.borrow_mut().retain(|l| !new.iter().any(|n| n.lines.iter().any(|k| l.is_over(*k))));
        i.laid.borrow_mut().extend(new);
        self.select(None);
    }

    /// The translation that is there.
    fn laid_at(&self, x: f64, y: f64) -> Option<usize> {
        let line = self.said()?.over(self.in_picture(x, y))?;
        self.imp().laid.borrow().iter().position(|l| l.is_over(line))
    }

    /// What the menu at this place of the widget offers.
    pub fn menu_at(&self, x: f64, y: f64) -> gio::Menu {
        let menu = gio::Menu::new();
        let section = |items: &[(&str, &str)]| {
            let s = gio::Menu::new();
            items.iter().for_each(|(label, name)| s.append(Some(label), Some(&format!("text.{name}"))));
            menu.append_section(None, &s);
        };
        if self.over_lifted(x, y) {
            for (label, name) in [("Copy", "copy"), ("Save…", "save"), ("Look Up Online", "look-up")] {
                menu.append(Some(label), Some(&format!("lift.{name}")));
            }
            return menu;
        }
        let at = self.laid_at(x, y);
        self.imp().pointed.set(at);
        if at.is_some() {
            section(&[("Copy Translation", "copy-translation"), ("Show Original", "original")]);
        }
        if self.selected().is_some() {
            section(&[("Copy", "copy"), ("Search the Web", "search"), ("Translate", "translate")]);
        }
        menu
    }

    pub fn pointed(&self) -> Option<String> {
        let i = self.imp();
        i.laid.borrow().get(i.pointed.get()?).map(|l| l.text.clone())
    }

    pub fn show_original(&self) {
        let i = self.imp();
        let mut laid = i.laid.borrow_mut();
        if let Some(at) = i.pointed.take().filter(|at| *at < laid.len()) {
            laid.remove(at);
        }
        self.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        assert_eq!(language("Das Betreten der Baustelle ist strengstens verboten"), Some("de"));
        assert_eq!(language("12:30"), None);
        // its own language, and what cannot be told
        assert_eq!(way("Entering the construction site is strictly prohibited for everyone", "", "en"), Err(format!("This is {} already", langs::name("en"))));
        assert!(way("Menu", "Menu", "en").unwrap_err().contains("not clear"));
        // no words, whatever is around it
        assert!(way("·", "Das Betreten der Baustelle ist strengstens verboten", "en").unwrap_err().contains("no words"));
    }
}
