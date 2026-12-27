//! libmpv: the few functions of its C API the player needs, and a safe
//! handle around them. Everything goes over the main loop: mpv's own threads
//! only wake it up.

use glib::ffi::gpointer;
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::rc::Rc;

#[repr(C)]
#[derive(Clone, Copy)]
union NodeValue {
    string: *mut c_char,
    flag: c_int,
    int: i64,
    double: f64,
    list: *mut NodeList,
    bytes: *mut ByteArray,
}
#[repr(C)]
struct Node {
    u: NodeValue,
    format: c_int,
}
#[repr(C)]
struct NodeList {
    num: c_int,
    values: *mut Node,
    keys: *mut *mut c_char,
}
#[repr(C)]
struct ByteArray {
    data: *const u8,
    size: usize,
}
#[repr(C)]
struct RawEvent {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *mut c_void,
}
#[repr(C)]
struct EventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}
#[repr(C)]
struct EventEndFile {
    reason: c_int,
    error: c_int,
}
#[repr(C)]
struct EventHook {
    name: *const c_char,
    id: u64,
}
#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}
#[repr(C)]
struct GlInit {
    get_proc_address: extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    ctx: *mut c_void,
}
#[repr(C)]
struct Fbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

#[link(name = "mpv")]
extern "C" {
    fn mpv_create() -> *mut c_void;
    fn mpv_initialize(h: *mut c_void) -> c_int;
    fn mpv_terminate_destroy(h: *mut c_void);
    fn mpv_error_string(e: c_int) -> *const c_char;
    fn mpv_set_option_string(h: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    fn mpv_set_property_string(h: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    fn mpv_command_async(h: *mut c_void, reply: u64, args: *const *const c_char) -> c_int;
    fn mpv_get_property(h: *mut c_void, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    fn mpv_set_property(h: *mut c_void, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    fn mpv_observe_property(h: *mut c_void, reply: u64, name: *const c_char, format: c_int) -> c_int;
    fn mpv_free_node_contents(n: *mut Node);
    fn mpv_wait_event(h: *mut c_void, timeout: f64) -> *mut RawEvent;
    fn mpv_set_wakeup_callback(h: *mut c_void, f: Option<extern "C" fn(*mut c_void)>, d: *mut c_void);
    fn mpv_hook_add(h: *mut c_void, reply: u64, name: *const c_char, priority: c_int) -> c_int;
    fn mpv_hook_continue(h: *mut c_void, id: u64) -> c_int;
    fn mpv_render_context_create(r: *mut *mut c_void, h: *mut c_void, params: *mut RenderParam) -> c_int;
    fn mpv_render_context_set_update_callback(r: *mut c_void, f: Option<extern "C" fn(*mut c_void)>, d: *mut c_void);
    fn mpv_render_context_update(r: *mut c_void) -> u64;
    fn mpv_render_context_render(r: *mut c_void, params: *mut RenderParam) -> c_int;
    fn mpv_render_context_free(r: *mut c_void);
}

const NODE: c_int = 6;

unsafe fn text(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
}

unsafe fn value(n: &Node) -> Value {
    let items = |l: *mut NodeList| -> &[Node] {
        match l.as_ref() {
            Some(l) if l.num > 0 => std::slice::from_raw_parts(l.values, l.num as usize),
            _ => &[],
        }
    };
    match n.format {
        1 | 2 => text(n.u.string).into(),
        3 => (n.u.flag != 0).into(),
        4 => n.u.int.into(),
        5 => n.u.double.into(),
        7 => items(n.u.list).iter().map(|v| value(v)).collect::<Vec<_>>().into(),
        8 => {
            let mut map = Map::new();
            for (i, v) in items(n.u.list).iter().enumerate() {
                map.insert(text(*(*n.u.list).keys.add(i)), value(v));
            }
            map.into()
        }
        _ => Value::Null,
    }
}

fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

fn check(e: c_int) -> Result<(), String> {
    if e >= 0 { Ok(()) } else { Err(unsafe { text(mpv_error_string(e)) }) }
}

/// The picture of a video as it is in the file: not turned, without subtitles.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    /// blue, green, red and nothing
    pub pixels: Vec<u8>,
}

unsafe fn frame(n: &Node) -> Option<Frame> {
    let list = (n.format == 8).then(|| n.u.list.as_ref()).flatten()?;
    let get = |name: &CStr| (0..list.num as usize).find(|i| CStr::from_ptr(*list.keys.add(*i)) == name).map(|i| &*list.values.add(i));
    let number = |name| get(name).filter(|n| n.format == 4).and_then(|n| usize::try_from(n.u.int).ok());
    let (width, height, stride) = (number(c"w")?, number(c"h")?, number(c"stride")?);
    let data = get(c"data").filter(|n| n.format == 9)?.u.bytes.as_ref()?;
    let whole = width > 0 && height > 0 && stride >= width * 4 && data.size >= stride * (height - 1) + width * 4;
    (whole && value(get(c"format")?) == "bgr0").then(|| Frame { width, height, stride, pixels: std::slice::from_raw_parts(data.data, data.size).to_vec() })
}

#[derive(Debug, PartialEq)]
pub enum Event {
    /// an observed property has this value now
    Property(String, Value),
    /// a file is about to be opened: `Mpv::go_on` lets mpv continue
    Load(u64),
    Loaded,
    /// playing (again) after loading or seeking
    Restart,
    /// a file ended; with a message when it could not be played
    End(Option<String>),
}

/// Wakes the main loop from any thread; many wakes are one.
struct Waker(async_channel::Sender<()>);

extern "C" fn wake(d: *mut c_void) {
    let _ = unsafe { &*(d as *const Waker) }.0.try_send(());
}

fn on_wake(f: impl Fn() + 'static) -> Box<Waker> {
    let (tx, rx) = async_channel::bounded(1);
    glib::spawn_future_local(async move {
        while rx.recv().await.is_ok() {
            f();
        }
    });
    Box::new(Waker(tx))
}

type Listener = Box<dyn Fn(Event)>;

pub struct Mpv {
    h: *mut c_void,
    /// null when nothing is drawn; shared with what is waiting to draw
    render: Rc<Cell<*mut c_void>>,
    waker: RefCell<Option<Box<Waker>>>,
    draw_waker: RefCell<Option<Box<Waker>>>,
    listener: RefCell<Option<Rc<Listener>>>,
    /// who asked for a frame: the number of the request
    frames: RefCell<Vec<(u64, async_channel::Sender<Option<Frame>>)>>,
    asked: Cell<u64>,
}

impl Mpv {
    pub fn new(options: &[(&str, &str)]) -> Result<Rc<Mpv>, String> {
        unsafe {
            // mpv refuses to start with a decimal comma; GTK sets the user's
            libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
            let h = mpv_create();
            if h.is_null() {
                return Err("mpv does not start".into());
            }
            for (k, v) in options {
                // an mpv without Lua has no ytdl to switch off
                let failed = check(mpv_set_option_string(h, c(k).as_ptr(), c(v).as_ptr())).err();
                if let Some(e) = failed.filter(|_| *k != "ytdl") {
                    eprintln!("splash-media: mpv option {k}={v}: {e}");
                }
            }
            if let Err(e) = check(mpv_initialize(h)) {
                mpv_terminate_destroy(h);
                return Err(e);
            }
            mpv_hook_add(h, 0, c"on_load".as_ptr(), 50);
            let m = Rc::new(Mpv { h, render: Rc::new(Cell::new(std::ptr::null_mut())), waker: RefCell::default(), draw_waker: RefCell::default(), listener: RefCell::default(), frames: RefCell::default(), asked: Cell::new(0) });
            let weak = Rc::downgrade(&m);
            let waker = on_wake(move || {
                if let Some(m) = weak.upgrade() {
                    m.events();
                }
            });
            mpv_set_wakeup_callback(h, Some(wake), &*waker as *const Waker as *mut c_void);
            m.waker.replace(Some(waker));
            Ok(m)
        }
    }

    pub fn listen(&self, f: impl Fn(Event) + 'static) {
        self.listener.replace(Some(Rc::new(Box::new(f))));
    }

    pub fn observe(&self, names: &[&str]) {
        for n in names {
            unsafe { mpv_observe_property(self.h, 0, c(n).as_ptr(), NODE) };
        }
    }

    fn events(&self) {
        loop {
            let event = unsafe {
                let e = &*mpv_wait_event(self.h, 0.0);
                match e.id {
                    0 => return,
                    5 => {
                        // (0: a command nobody waits for)
                        let at = self.frames.borrow().iter().position(|f| f.0 == e.userdata);
                        if let Some(i) = at {
                            let one = if e.error >= 0 && !e.data.is_null() { frame(&*(e.data as *const Node)) } else { None };
                            let _ = self.frames.borrow_mut().remove(i).1.try_send(one);
                        }
                        continue;
                    }
                    7 => {
                        let end = &*(e.data as *const EventEndFile);
                        // 4: an error
                        Event::End((end.reason == 4).then(|| text(mpv_error_string(end.error))))
                    }
                    8 => Event::Loaded,
                    21 => Event::Restart,
                    22 => {
                        let p = &*(e.data as *const EventProperty);
                        Event::Property(text(p.name), if p.format == NODE { value(&*(p.data as *const Node)) } else { Value::Null })
                    }
                    25 => Event::Load((*(e.data as *const EventHook)).id),
                    _ => continue,
                }
            };
            let listener = self.listener.borrow().clone();
            match (listener, event) {
                (Some(l), e) => l(e),
                (None, Event::Load(id)) => self.go_on(id),
                _ => {}
            }
        }
    }

    pub fn go_on(&self, id: u64) {
        unsafe { mpv_hook_continue(self.h, id) };
    }

    /// The picture that is shown now.
    pub async fn frame(&self) -> Option<Frame> {
        let (tx, rx) = async_channel::bounded(1);
        self.asked.set(self.asked.get() + 1);
        self.frames.borrow_mut().push((self.asked.get(), tx));
        // (without waiting: mpv may need this thread to draw it)
        self.run(self.asked.get(), &["screenshot-raw", "video"]);
        rx.recv().await.ok()?
    }

    pub fn command(&self, args: &[&str]) {
        self.run(0, args);
    }

    fn run(&self, reply: u64, args: &[&str]) {
        let args: Vec<CString> = args.iter().map(|a| c(a)).collect();
        let mut p: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        p.push(std::ptr::null());
        if let Err(e) = check(unsafe { mpv_command_async(self.h, reply, p.as_ptr()) }) {
            eprintln!("splash-media: mpv {}: {e}", args[0].to_string_lossy());
            self.frames.borrow_mut().retain(|f| f.0 != reply);
        }
    }

    pub fn set(&self, name: &str, value: &str) {
        if let Err(e) = check(unsafe { mpv_set_property_string(self.h, c(name).as_ptr(), c(value).as_ptr()) }) {
            eprintln!("splash-media: mpv {name}={value}: {e}");
        }
    }

    pub fn get(&self, name: &str) -> Value {
        let mut n = Node { u: NodeValue { int: 0 }, format: 0 };
        unsafe {
            if mpv_get_property(self.h, c(name).as_ptr(), NODE, &mut n as *mut Node as *mut c_void) < 0 {
                return Value::Null;
            }
            let v = value(&n);
            mpv_free_node_contents(&mut n);
            v
        }
    }

    /// Gives what plays these chapters: where they start, and their names.
    pub fn set_chapters(&self, chapters: &[(f64, String)]) {
        let titles: Vec<CString> = chapters.iter().map(|(_, t)| c(t)).collect();
        let mut keys = [c"time".as_ptr() as *mut c_char, c"title".as_ptr() as *mut c_char];
        // 1: text, 5: a number, 7: a list, 8: a map
        let mut fields: Vec<[Node; 2]> = chapters.iter().zip(&titles).map(|((at, _), t)| [Node { u: NodeValue { double: *at }, format: 5 }, Node { u: NodeValue { string: t.as_ptr() as *mut c_char }, format: 1 }]).collect();
        let mut maps: Vec<NodeList> = fields.iter_mut().map(|f| NodeList { num: 2, values: f.as_mut_ptr(), keys: keys.as_mut_ptr() }).collect();
        let mut nodes: Vec<Node> = maps.iter_mut().map(|m| Node { u: NodeValue { list: m }, format: 8 }).collect();
        let mut list = NodeList { num: nodes.len() as c_int, values: nodes.as_mut_ptr(), keys: std::ptr::null_mut() };
        let mut all = Node { u: NodeValue { list: &mut list }, format: 7 };
        // mpv copies all of it
        if let Err(e) = check(unsafe { mpv_set_property(self.h, c"chapter-list".as_ptr(), NODE, &mut all as *mut Node as *mut c_void) }) {
            eprintln!("splash-media: mpv chapters: {e}");
        }
    }

    pub fn number(&self, name: &str) -> f64 {
        self.get(name).as_f64().unwrap_or(0.0)
    }

    /// Starts drawing into the current OpenGL context; `redraw` is called
    /// for each new picture. `wayland`: the wl_display, for decoding on the GPU.
    pub fn start_drawing(&self, wayland: gpointer, redraw: impl Fn() + 'static) -> Result<(), String> {
        let mut init = GlInit { get_proc_address: gl_function, ctx: std::ptr::null_mut() };
        let mut params = vec![
            RenderParam { kind: 1, data: c"opengl".as_ptr() as *mut c_void },
            RenderParam { kind: 2, data: &mut init as *mut GlInit as *mut c_void },
        ];
        if !wayland.is_null() {
            params.push(RenderParam { kind: 9, data: wayland });
        }
        params.push(RenderParam { kind: 0, data: std::ptr::null_mut() });
        let mut r = std::ptr::null_mut();
        check(unsafe { mpv_render_context_create(&mut r, self.h, params.as_mut_ptr()) })?;
        self.render.set(r);
        let now = self.render.clone();
        let waker = on_wake(move || {
            // a wake can still be queued when the context is gone
            let r = now.get();
            // 1: there is a new picture
            if !r.is_null() && unsafe { mpv_render_context_update(r) } & 1 != 0 {
                redraw();
            }
        });
        unsafe { mpv_render_context_set_update_callback(r, Some(wake), &*waker as *const Waker as *mut c_void) };
        self.draw_waker.replace(Some(waker));
        Ok(())
    }

    /// Draws the current picture into the bound framebuffer.
    pub fn draw(&self, w: i32, h: i32) {
        let r = self.render.get();
        if r.is_null() {
            return;
        }
        let mut fbo = Fbo { fbo: bound_framebuffer(), w, h, internal_format: 0 };
        let (mut flip, mut block): (c_int, c_int) = (1, 0);
        let mut params = [
            RenderParam { kind: 3, data: &mut fbo as *mut Fbo as *mut c_void },
            RenderParam { kind: 4, data: &mut flip as *mut c_int as *mut c_void },
            RenderParam { kind: 12, data: &mut block as *mut c_int as *mut c_void },
            RenderParam { kind: 0, data: std::ptr::null_mut() },
        ];
        unsafe { mpv_render_context_render(r, params.as_mut_ptr()) };
    }

    /// Before the OpenGL context goes, while it is current.
    pub fn stop_drawing(&self) {
        let r = self.render.replace(std::ptr::null_mut());
        if !r.is_null() {
            unsafe {
                mpv_render_context_set_update_callback(r, None, std::ptr::null_mut());
                self.draw_waker.replace(None);
                mpv_render_context_free(r);
            }
        }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        self.stop_drawing();
        unsafe {
            mpv_set_wakeup_callback(self.h, None, std::ptr::null_mut());
            mpv_terminate_destroy(self.h);
        }
    }
}

/// OpenGL functions come from EGL; from GLX where GTK uses that (some X11).
extern "C" fn gl_function(_: *mut c_void, name: *const c_char) -> *mut c_void {
    type Get = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type Current = unsafe extern "C" fn() -> *mut c_void;
    unsafe fn find(lib: &CStr, name: &CStr) -> *mut c_void {
        let l = libc::dlopen(lib.as_ptr(), libc::RTLD_LAZY);
        if l.is_null() { l } else { libc::dlsym(l, name.as_ptr()) }
    }
    unsafe {
        let current = find(c"libEGL.so.1", c"eglGetCurrentContext");
        let egl = !current.is_null() && !std::mem::transmute::<*mut c_void, Current>(current)().is_null();
        let get = if egl { find(c"libEGL.so.1", c"eglGetProcAddress") } else { find(c"libGLX.so.0", c"glXGetProcAddressARB") };
        if get.is_null() { get } else { std::mem::transmute::<*mut c_void, Get>(get)(name) }
    }
}

/// What draws, in the current OpenGL context: "llvmpipe (LLVM ...)".
pub fn renderer() -> String {
    let f = gl_function(std::ptr::null_mut(), c"glGetString".as_ptr());
    if f.is_null() {
        return String::new();
    }
    // 0x1F01: GL_RENDERER
    unsafe { text(std::mem::transmute::<*mut c_void, unsafe extern "C" fn(u32) -> *const c_char>(f)(0x1F01)) }
}

fn bound_framebuffer() -> c_int {
    let mut fbo = 0;
    let f = gl_function(std::ptr::null_mut(), c"glGetIntegerv".as_ptr());
    if !f.is_null() {
        // 0x8CA6: GL_DRAW_FRAMEBUFFER_BINDING
        unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(u32, *mut c_int)>(f)(0x8CA6, &mut fbo) };
    }
    fbo
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One at a time: both use GLib's main context, which has one owner.
    static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn values() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let m = Mpv::new(&[("vo", "null"), ("ao", "null"), ("idle", "yes")]).unwrap();
        m.set("volume", "42");
        assert_eq!(m.number("volume"), 42.0);
        assert_eq!(m.get("pause"), Value::Bool(false));
        assert_eq!(m.get("playlist"), Value::Array(vec![]));
        assert!(m.get("track-list").is_array());
        assert_eq!(m.get("no-such-thing"), Value::Null);
        m.set("volume", "a\0b");
        assert_eq!(m.number("volume"), 42.0);
    }

    #[test]
    fn what_mpv_does_not_know() {
        // told on stderr, and it goes on
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let m = Mpv::new(&[("vo", "null"), ("ao", "null"), ("idle", "yes"), ("no-such-option", "1")]).unwrap();
        m.command(&["no-such-command"]);
        m.set_chapters(&[(0.0, "One".into())]);
        assert_eq!(m.get("chapter-list"), Value::Array(vec![]));
        m.draw(10, 10);
    }
}
