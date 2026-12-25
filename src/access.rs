//! The text of a picture for the accessibility bus (AT-SPI): what it says,
//! where each character is and what is selected, which can be changed too. So
//! the points at selected text (SplashShell) are there in a picture as well.
//!
//! Not GtkAccessibleText: only GTK 4.22 lets a selection be changed by that.

use crate::text::{Spot, Text};
use crate::viewer::Canvas;
use gtk::prelude::*;
use gtk::{gio, glib, graphene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const PATH: &str = "/com/splashos/media/picture_text";
const EVENTS: &str = "org.a11y.atspi.Event.Object";
/// AT-SPI's role "text", and coordinates of the window.
const ROLE: u32 = 61;
const SCREEN: u32 = 0;
const ALL: &str = r#"<node>
<interface name="org.a11y.atspi.Accessible">
<property name="Name" type="s" access="read"/><property name="Description" type="s" access="read"/>
<property name="Parent" type="(so)" access="read"/><property name="ChildCount" type="i" access="read"/>
<method name="GetRole"><arg direction="out" type="u"/></method>
<method name="GetIndexInParent"><arg direction="out" type="i"/></method>
<method name="GetInterfaces"><arg direction="out" type="as"/></method>
</interface>
<interface name="org.a11y.atspi.Component">
<method name="GetExtents"><arg direction="in" type="u"/><arg direction="out" type="(iiii)"/></method>
</interface>
<interface name="org.a11y.atspi.Text">
<property name="CharacterCount" type="i" access="read"/><property name="CaretOffset" type="i" access="read"/>
<method name="GetText"><arg direction="in" type="i"/><arg direction="in" type="i"/><arg direction="out" type="s"/></method>
<method name="GetNSelections"><arg direction="out" type="i"/></method>
<method name="GetSelection"><arg direction="in" type="i"/><arg direction="out" type="i"/><arg direction="out" type="i"/></method>
<method name="SetSelection"><arg direction="in" type="i"/><arg direction="in" type="i"/><arg direction="in" type="i"/><arg direction="out" type="b"/></method>
<method name="GetCharacterExtents"><arg direction="in" type="i"/><arg direction="in" type="u"/><arg direction="out" type="i"/><arg direction="out" type="i"/><arg direction="out" type="i"/><arg direction="out" type="i"/></method>
<method name="GetOffsetAtPoint"><arg direction="in" type="i"/><arg direction="in" type="i"/><arg direction="in" type="u"/><arg direction="out" type="i"/></method>
</interface>
</node>"#;

/// The lines are one text, with a break after each.
pub fn offset(text: &Text, (line, at): Spot) -> i32 {
    let before: usize = text.lines.iter().take(line).map(|l| l.text.len() + 1).sum();
    (before + at) as i32
}

pub fn spot(text: &Text, offset: i32) -> Option<Spot> {
    let mut left = usize::try_from(offset).ok()?;
    for (i, l) in text.lines.iter().enumerate() {
        if left <= l.text.len() {
            return Some((i, left));
        }
        left -= l.text.len() + 1;
    }
    None
}

fn all(text: &Text) -> Vec<char> {
    text.lines.iter().flat_map(|l| l.text.iter().copied().chain(['\n'])).collect()
}

pub struct Access {
    canvas: glib::WeakRef<Canvas>,
    select: Box<dyn Fn(Option<(Spot, Spot)>)>,
    bus: RefCell<Option<gio::DBusConnection>>,
    connecting: Cell<bool>,
    said: Cell<Option<(Spot, Spot)>>,
}

impl Access {
    /// `select`: something else is to be selected.
    pub fn new(canvas: &Canvas, select: impl Fn(Option<(Spot, Spot)>) + 'static) -> Rc<Access> {
        Rc::new(Access { canvas: canvas.downgrade(), select: Box::new(select), bus: RefCell::default(), connecting: Cell::new(false), said: Cell::new(None) })
    }

    /// Something else is selected. There is nothing on the bus before the
    /// first time, nor when nobody listens there.
    pub fn changed(self: &Rc<Self>) {
        let now = self.canvas.upgrade().and_then(|c| c.selected());
        if self.said.replace(now) == now {
            return;
        }
        if self.bus.borrow().as_ref().is_some_and(|b| !b.is_closed()) {
            return self.say();
        }
        if now.is_none() || self.connecting.replace(true) {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            if let Some(bus) = me.connect().await {
                me.bus.replace(Some(bus));
                me.say();
            }
            me.connecting.set(false);
        });
    }

    fn say(&self) {
        if let Some(bus) = &*self.bus.borrow() {
            let more = glib::VariantDict::new(None).end();
            let _ = bus.emit_signal(None, PATH, EVENTS, "TextSelectionChanged", Some(&("", 0i32, 0i32, 0i32.to_variant(), more).to_variant_tuple()));
        }
    }

    async fn connect(self: &Rc<Self>) -> Option<gio::DBusConnection> {
        let session = gio::bus_get_future(gio::BusType::Session).await.ok()?;
        let ask = |interface, method, args: Option<glib::Variant>| {
            let s = session.clone();
            async move { s.call_future(Some("org.a11y.Bus"), "/org/a11y/bus", interface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 5000).await.ok() }
        };
        let on = ask("org.freedesktop.DBus.Properties", "Get", Some(("org.a11y.Status", "IsEnabled").to_variant())).await?;
        if on.child_value(0).as_variant()?.get::<bool>() != Some(true) {
            return None;
        }
        let address: String = ask("org.a11y.Bus", "GetAddress", None).await?.child_value(0).get()?;
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let bus = gio::DBusConnection::for_address_future(&address, flags, None).await.ok()?;
        bus.set_exit_on_close(false);
        let node = gio::DBusNodeInfo::for_xml(ALL).expect("the interfaces are fine");
        for interface in node.interfaces() {
            let (me, other) = (Rc::downgrade(self), Rc::downgrade(self));
            bus.register_object(PATH, interface)
                .method_call(move |_, _, _, _, method, args, call| match me.upgrade().and_then(|a| a.answer(method, &args)) {
                    Some(v) => call.return_value(Some(&v)),
                    None => call.return_error(gio::DBusError::Failed, "There is no such text"),
                })
                .property(move |_, _, _, _, name| other.upgrade().and_then(|a| a.property(name)).unwrap_or_else(|| 0i32.to_variant()))
                .build()
                .ok()?;
        }
        Some(bus)
    }

    fn property(&self, name: &str) -> Option<glib::Variant> {
        let canvas = self.canvas.upgrade()?;
        let text = canvas.said();
        Some(match name {
            "Name" | "Description" => "".to_variant(),
            // (without one the places count from the window, as they do)
            "Parent" => ("", glib::variant::ObjectPath::try_from("/org/a11y/atspi/null").ok()?).to_variant(),
            "CharacterCount" => text.as_ref().map_or(0, |t| all(t).len() as i32).to_variant(),
            "CaretOffset" => text.as_ref().zip(canvas.selected()).map_or(0, |(t, (_, b))| offset(t, b)).to_variant(),
            _ => 0i32.to_variant(),
        })
    }

    fn answer(&self, method: &str, args: &glib::Variant) -> Option<glib::Variant> {
        let canvas = self.canvas.upgrade()?;
        let number = |i: usize| args.child_value(i).get::<i32>();
        // from the window
        let place = |r: graphene::Rect| (r.x().round() as i32, r.y().round() as i32, r.width().round() as i32, r.height().round() as i32);
        let root = canvas.root()?;
        match method {
            "GetRole" => return Some((ROLE,).to_variant()),
            "GetIndexInParent" => return Some((-1i32,).to_variant()),
            "GetInterfaces" => return Some((vec!["org.a11y.atspi.Accessible", "org.a11y.atspi.Component", "org.a11y.atspi.Text"],).to_variant()),
            "GetExtents" => {
                let seen = canvas.is_mapped() && args.child_value(0).get::<u32>() != Some(SCREEN);
                return seen.then(|| canvas.compute_bounds(&root)).flatten().map(|b| (place(b),).to_variant());
            }
            _ => {}
        }
        let text = canvas.said()?;
        let selected = canvas.selected().map(|(a, b)| (offset(&text, a.min(b)), offset(&text, a.max(b))));
        match method {
            "GetText" => {
                let all = all(&text);
                let to = usize::try_from(number(1)?).map_or(all.len(), |n| n.min(all.len()));
                let from = usize::try_from(number(0)?).unwrap_or(0).min(to);
                Some((all[from..to].iter().collect::<String>(),).to_variant())
            }
            "GetNSelections" => Some((i32::from(selected.is_some()),).to_variant()),
            "GetSelection" => selected.filter(|_| number(0) == Some(0)).map(|s| s.to_variant()),
            "SetSelection" => {
                let (a, b) = (spot(&text, number(1)?), spot(&text, number(2)?));
                let new = a.zip(b).filter(|(a, b)| a < b && number(0) == Some(0));
                // (what is selected already stays the way it was dragged)
                if new.is_some() && selected != Some((number(1)?, number(2)?)) {
                    (self.select)(new);
                }
                Some((new.is_some(),).to_variant())
            }
            "GetCharacterExtents" if canvas.is_mapped() && args.child_value(1).get::<u32>() != Some(SCREEN) => {
                let (line, at) = spot(&text, number(0)?)?;
                let n = text.lines[line].text.len();
                // the break is a line's end, without a width
                let (one, thin) = if at < n { (at, false) } else { (n.checked_sub(1)?, true) };
                let quad = *text.marks((line, one), (line, one + 1)).first()?;
                let at: Vec<_> = (if thin { [quad[1], quad[1], quad[2], quad[2]] } else { quad }).into_iter().map(|p| canvas.on_screen(p)).collect();
                let least = |f: fn(&(f64, f64)) -> f64| at.iter().map(f).fold(f64::INFINITY, f64::min);
                let most = |f: fn(&(f64, f64)) -> f64| at.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
                let (x, y, right, bottom) = (least(|p| p.0), least(|p| p.1), most(|p| p.0), most(|p| p.1));
                let from = canvas.compute_point(&root, &graphene::Point::new(x as f32, y as f32))?;
                Some(place(graphene::Rect::new(from.x(), from.y(), (right - x) as f32, (bottom - y).max(1.0) as f32)).to_variant())
            }
            "GetOffsetAtPoint" if args.child_value(2).get::<u32>() != Some(SCREEN) => {
                let at = root.compute_point(&canvas, &graphene::Point::new(number(0)? as f32, number(1)? as f32))?;
                let near = text.near(canvas.in_picture(at.x().into(), at.y().into()))?;
                Some((offset(&text, near),).to_variant())
            }
            _ => None,
        }
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        if let Some(bus) = self.bus.take() {
            bus.close(gio::Cancellable::NONE, |_| {});
        }
    }
}

/// (a tuple with a variant and a dictionary in it)
trait Tuple {
    fn to_variant_tuple(self) -> glib::Variant;
}

impl Tuple for (&str, i32, i32, glib::Variant, glib::Variant) {
    fn to_variant_tuple(self) -> glib::Variant {
        glib::Variant::tuple_from_iter([self.0.to_variant(), self.1.to_variant(), self.2.to_variant(), glib::Variant::from_variant(&self.3), self.4])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_text() {
        let line = |y: u32, s: &str| format!(r#"{{"quad":[[0,{y}],[9,{y}],[9,{0}],[0,{0}]],"text":"{s}","at":[0.1,0.5,0.9]}}"#, y + 5);
        let t = Text::parse(&format!(r#"{{"lines":[{},{}]}}"#, line(0, "één"), line(10, "two"))).unwrap();
        assert_eq!(all(&t).into_iter().collect::<String>(), "één\ntwo\n");
        assert_eq!((offset(&t, (0, 3)), offset(&t, (1, 0)), offset(&t, (1, 3))), (3, 4, 7));
        for at in 0..=7 {
            assert_eq!(offset(&t, spot(&t, at).unwrap()), at);
        }
        assert_eq!((spot(&t, 8), spot(&t, -1)), (None, None));
    }
}
