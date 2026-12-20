//! A page of the DOM layer on its own: a Blitz document, a QuickJS context, and the host side the way
//! `html_js/view.rs` will do it (budget, tasks, a clock the test moves), with input helpers and a painter.
//! Included, with `#[path]`, by tests/html_js_dom.rs and examples/html_js_dom.rs. The layer and the types it shares with
//! the view come from the crate (`pleamar::html_js_testing`), the same ones the view uses.

#![allow(dead_code)]

use pleamar::html_js_testing::{Bindings, DocHandle, FaultKind, HostHooks, JsFault, LogLevel, dom};
use anyrender::{AntiAliasing, PaintScene as _, render_to_buffer};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::util::Color;
use blitz_dom::{DocumentConfig, FontContext};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::events::*;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request, Url};
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;
use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};
use peniko::Fill;
use peniko::kurbo::Rect;
use rquickjs::{Context, Ctx, Runtime};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Files only, like html.rs of pleamar: a document of the corpus may link its own CSS and images.
struct Local;
impl NetProvider for Local {
    fn fetch(&self, _doc: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url;
        match url.scheme() {
            "file" => match url.to_file_path().ok().and_then(|p| std::fs::read(p).ok()) {
                Some(b) => handler.bytes(url.to_string(), Bytes::from(b)),
                None => handler.error(url.to_string(), "that file is not here".into()),
            },
            "data" => match data_url::DataUrl::process(url.as_str()).ok().and_then(|d| d.decode_to_vec().ok()) {
                Some((bytes, _)) => handler.bytes(url.to_string(), Bytes::from(bytes)),
                None => handler.error(url.to_string(), "a data: address that is not one".into()),
            },
            _ => handler.error(url.to_string(), "only file: and data: are served".into()),
        }
    }
}

pub struct Page {
    // Drop order matters: the bindings (they hold JS values) go before the context and the runtime.
    pub b: Bindings,
    pub ctx: Context,
    pub rt: Runtime,
    pub doc: DocHandle,
    pub now: f64,
    pub w: u32,
    pub h: u32,
    pub scale: f32,
    pub logs: Arc<Mutex<Vec<(LogLevel, String)>>>,
    pub emitted: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
    pub state: Arc<Mutex<serde_json::Value>>,
    pub theme: Arc<Mutex<serde_json::Value>>,
    pub wakes: Arc<Mutex<u32>>,
    pub deadline: Rc<Cell<Option<Instant>>>,
    /// How long a task may run before the interrupt handler cuts it (like the view's budget).
    pub budget: Duration,
    pub cuts: u32,
}

pub fn fonts() -> FontContext {
    thread_local! { static F: RefCell<Option<FontContext>> = const { RefCell::new(None) }; }
    F.with(|f| f.borrow_mut().get_or_insert_with(FontContext::default).clone())
}

impl Page {
    pub fn new(html: &str, base_dir: &Path, w: u32, h: u32, scale: f32) -> Page {
        let base = Url::from_directory_path(base_dir).ok().map(|u| u.to_string());
        let doc = HtmlDocument::from_html(
            html,
            DocumentConfig {
                base_url: base,
                net_provider: Some(Arc::new(Local)),
                html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
                font_ctx: Some(fonts()),
                viewport: Some(Viewport::new((w as f32 * scale) as u32, (h as f32 * scale) as u32, scale, ColorScheme::Light)),
                ..Default::default()
            },
        );
        let mut base_doc = doc.into_inner();
        base_doc.resolve_at_time_origin();
        let doc = DocHandle::new(base_doc);

        let rt = Runtime::new().unwrap();
        rt.set_memory_limit(64 << 20);
        rt.set_max_stack_size(1 << 20);
        let deadline: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
        {
            let d = deadline.clone();
            rt.set_interrupt_handler(Some(Box::new(move || d.get().is_some_and(|t| Instant::now() > t))));
        }
        let ctx = Context::full(&rt).unwrap();

        let logs = Arc::new(Mutex::new(Vec::new()));
        let emitted = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(Mutex::new(serde_json::Value::Null));
        let theme = Arc::new(Mutex::new(serde_json::json!({ "scheme": "light", "vars": {} })));
        let wakes = Arc::new(Mutex::new(0u32));
        // The host side of a page with no scene: scripts are read from the case's folder (the view reads them through
        // its sandbox instead).
        let dir = base_dir.to_path_buf();
        let hooks = HostHooks {
            emit: { let e = emitted.clone(); Rc::new(move |n, v| e.lock().unwrap().push((n.to_string(), v))) },
            state_get: { let s = state.clone(); Rc::new(move || s.lock().unwrap().clone()) },
            state_set: { let s = state.clone(); Rc::new(move |v| *s.lock().unwrap() = v) },
            theme: { let t = theme.clone(); Rc::new(move || t.lock().unwrap().clone()) },
            log: { let l = logs.clone(); Rc::new(move |lv, m| l.lock().unwrap().push((lv, m.to_string()))) },
            wake: { let w = wakes.clone(); Rc::new(move || *w.lock().unwrap() += 1) },
            read_text: Rc::new(move |p| std::fs::read_to_string(dir.join(p)).map_err(|e| format!("{p}: {e}"))),
            base_dir: Rc::from(base_dir),
            ..HostHooks::quiet()
        };
        // The canvas draws its text with the document's fonts.
        dom::use_fonts(&fonts());
        let b = ctx.with(|c| dom::install(&c, doc.clone(), hooks)).expect("install");
        b.set_locale("en-US");
        b.set_epoch_ms(1_800_000_000_000.0);
        Page { rt, ctx, doc, b, now: 0.0, w, h, scale, logs, emitted, state, theme, wakes, deadline, budget: Duration::from_millis(250), cuts: 0 }
    }

    /// One task under the budget: journaled, committed if it went through, undone if it was cut.
    pub fn task<R>(&mut self, f: impl FnOnce(&Ctx<'_>, &Bindings) -> Result<R, JsFault>) -> Result<R, JsFault> {
        self.b.set_now(self.now);
        self.b.begin_task();
        self.deadline.set(Some(Instant::now() + self.budget));
        let r = { let b = &self.b; self.ctx.with(|c| f(&c, b)) };
        self.deadline.set(None);
        match &r {
            Ok(_) => self.b.commit_task(),
            Err(e) => {
                if matches!(e.kind, FaultKind::Interrupted | FaultKind::OutOfMemory) {
                    self.cuts += 1;
                }
                let b = &self.b;
                self.ctx.with(|c| b.abort_task(&c));
            }
        }
        r
    }

    pub fn run_scripts(&mut self) -> Result<(), JsFault> {
        self.deadline.set(None);
        let saved = self.budget;
        self.budget = Duration::from_secs(2);
        let r = self.task(|c, b| dom::run_scripts(c, b));
        self.budget = saved;
        r
    }

    /// Evaluate in the page; the result as a string (errors as `ERR: …`).
    pub fn eval(&mut self, src: &str) -> String {
        match self.task(|c, b| dom::eval(c, b, src)) {
            Ok(s) => s,
            Err(e) => format!("ERR: {e}"),
        }
    }

    pub fn log_lines(&self) -> Vec<String> {
        self.logs.lock().unwrap().iter().map(|(l, m)| format!("{l:?}: {m}")).collect()
    }
    pub fn errors(&self) -> Vec<String> {
        self.logs.lock().unwrap().iter().filter(|(l, _)| *l == LogLevel::Error).map(|(_, m)| m.clone()).collect()
    }

    /// Move the clock `ms` forward, running every timer and frame that comes due on the way.
    pub fn advance(&mut self, ms: f64) {
        let target = self.now + ms;
        for _ in 0..100_000 {
            match self.b.next_wake() {
                Some(t) if t <= target => {
                    self.now = t.max(self.now);
                    let now = self.now;
                    let _ = self.task(|c, b| dom::run_due(c, b, now).map(|_| ()));
                }
                _ => break,
            }
        }
        self.now = target;
    }

    fn ts(&self) -> Timestamp {
        Timestamp::from_duration(Duration::from_secs_f64(self.now.max(0.0) / 1000.0))
    }

    pub fn send(&mut self, data: UiEventData) -> Result<(), JsFault> {
        let ev = UiEvent::new(data, self.ts());
        self.task(|c, b| dom::dispatch(c, b, ev))
    }

    fn ptr(&self, x: f32, y: f32, down: bool) -> BlitzPointerEvent {
        BlitzPointerEvent {
            id: BlitzPointerId::MOUSE,
            is_primary: true,
            coords: PointerCoords { page_x: x, page_y: y, screen_x: x, screen_y: y, client_x: x, client_y: y },
            button: MouseEventButton::Main,
            buttons: if down { MouseEventButtons::Primary } else { MouseEventButtons::None },
            mods: Default::default(),
            details: PointerDetails { pressure: if down { 0.5 } else { 0.0 }, ..Default::default() },
            element: Point::default(),
            active_pointers: Default::default(),
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        let e = self.ptr(x, y, false);
        let _ = self.send(UiEventData::PointerMove(e));
    }
    pub fn down(&mut self, x: f32, y: f32) {
        let e = self.ptr(x, y, true);
        let _ = self.send(UiEventData::PointerDown(e));
    }
    pub fn up(&mut self, x: f32, y: f32) {
        let e = self.ptr(x, y, false);
        let _ = self.send(UiEventData::PointerUp(e));
    }
    pub fn click(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
        self.down(x, y);
        self.up(x, y);
    }
    pub fn wheel(&mut self, x: f32, y: f32, dx: f64, dy: f64) {
        let e = BlitzWheelEvent {
            delta: BlitzWheelDelta::Pixels(dx, dy),
            phase: BlitzWheelPhase::default(),
            source: BlitzWheelSource::default(),
            coords: PointerCoords { page_x: x, page_y: y, screen_x: x, screen_y: y, client_x: x, client_y: y },
            buttons: MouseEventButtons::None,
            mods: Default::default(),
            element: Point::default(),
        };
        self.move_to(x, y);
        let _ = self.send(UiEventData::Wheel(e));
    }

    /// The centre of the first element matching `sel` (in the page's own coordinates).
    pub fn centre_of(&mut self, sel: &str) -> Option<(f32, f32)> {
        let s = self.eval(&format!(
            "(function(){{var e=document.querySelector({});if(!e)return '';var r=e.getBoundingClientRect();return (r.left+r.width/2)+','+(r.top+r.height/2)}})()",
            serde_json::to_string(sel).unwrap()
        ));
        let (a, b) = s.split_once(',')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    }
    pub fn click_sel(&mut self, sel: &str) -> bool {
        match self.centre_of(sel) {
            Some((x, y)) => {
                self.click(x, y);
                true
            }
            None => false,
        }
    }
    pub fn hover_sel(&mut self, sel: &str) -> bool {
        match self.centre_of(sel) {
            Some((x, y)) => {
                self.move_to(x, y);
                true
            }
            None => false,
        }
    }

    fn key_event(&self, key: Key, text: Option<&str>, mods: Modifiers, pressed: bool) -> BlitzKeyEvent {
        BlitzKeyEvent {
            key,
            code: Code::Unidentified,
            modifiers: mods,
            location: Location::Standard,
            is_auto_repeating: false,
            is_composing: false,
            state: if pressed { KeyState::Pressed } else { KeyState::Released },
            text: text.map(Into::into),
        }
    }

    /// A key by its DOM name: `Enter`, `Tab`, `Backspace`, `Escape`, `ArrowLeft`… or one character.
    pub fn press(&mut self, name: &str, mods: Modifiers) {
        let (key, text) = match name {
            "Enter" => (Key::Named(NamedKey::Enter), Some("\n")),
            "Tab" => (Key::Named(NamedKey::Tab), None),
            "Backspace" => (Key::Named(NamedKey::Backspace), None),
            "Delete" => (Key::Named(NamedKey::Delete), None),
            "Escape" => (Key::Named(NamedKey::Escape), None),
            "ArrowLeft" => (Key::Named(NamedKey::ArrowLeft), None),
            "ArrowRight" => (Key::Named(NamedKey::ArrowRight), None),
            "ArrowUp" => (Key::Named(NamedKey::ArrowUp), None),
            "ArrowDown" => (Key::Named(NamedKey::ArrowDown), None),
            "Home" => (Key::Named(NamedKey::Home), None),
            "End" => (Key::Named(NamedKey::End), None),
            " " | "Space" => (Key::Character(" ".into()), Some(" ")),
            c => (Key::Character(c.into()), Some(c)),
        };
        let d = self.key_event(key.clone(), text, mods, true);
        let _ = self.send(UiEventData::KeyDown(d));
        let u = self.key_event(key, text, mods, false);
        let _ = self.send(UiEventData::KeyUp(u));
    }
    pub fn type_text(&mut self, s: &str) {
        for ch in s.chars() {
            self.press(&ch.to_string(), Modifiers::empty());
        }
    }

    /// Paint what is in the document now: RGBA, `w*scale` × `h*scale`.
    pub fn paint(&mut self) -> Vec<u8> {
        let ts = self.ts();
        let (pw, ph) = ((self.w as f32 * self.scale) as u32, (self.h as f32 * self.scale) as u32);
        let scale = self.scale as f64;
        let mut d = self.doc.borrow_mut();
        d.resolve_frame(ts);
        render_to_buffer::<VelloCpuImageRenderer, _>(
            |s| {
                s.fill(Fill::NonZero, Default::default(), Color::WHITE, Default::default(), &Rect::new(0.0, 0.0, pw as f64, ph as f64), AntiAliasing::Enabled);
                paint_scene(s, &mut *d, scale, pw, ph, 0, 0);
            },
            pw,
            ph,
        )
    }

    pub fn save_png(&mut self, path: &Path) {
        let rgba = self.paint();
        let (pw, ph) = ((self.w as f32 * self.scale) as u32, (self.h as f32 * self.scale) as u32);
        image::RgbaImage::from_raw(pw, ph, rgba).expect("frame size").save(path).expect("write png");
    }

    /// The interaction scripts of the corpus (`steps.json`): the same list drives Chromium (reference/run.mjs).
    /// `{"click":"sel"}` `{"click":[x,y]}` `{"hover":"sel"}` `{"hover":[x,y]}` `{"type":"text"}` `{"press":"Enter"}` (+`ctrl`/`shift`)
    /// `{"wait":ms}` `{"wheel":["sel",dx,dy]}` `{"drag":["sel",dx,dy]}` `{"eval":"js"}` `{"focus":"sel"}`.
    /// Returns what went wrong (a selector that matches nothing), empty if all went well.
    pub fn run_steps(&mut self, steps: &[serde_json::Value]) -> Vec<String> {
        let mut bad = Vec::new();
        for st in steps {
            let o = st.as_object().expect("a step is an object");
            // `press` carries modifiers next to the key, so find the verb by name, not by position.
            let k = ["click", "hover", "focus", "type", "press", "wait", "wheel", "drag", "eval"].into_iter().find(|k| o.contains_key(*k)).unwrap_or("?");
            let v = o.get(k).unwrap_or(&serde_json::Value::Null);
            match k {
                "click" => match v {
                    serde_json::Value::String(sel) => {
                        if !self.click_sel(sel) {
                            bad.push(format!("click: no {sel}"));
                        }
                    }
                    _ => self.click(v[0].as_f64().unwrap() as f32, v[1].as_f64().unwrap() as f32),
                },
                "hover" => match v {
                    serde_json::Value::String(sel) => {
                        if !self.hover_sel(sel) {
                            bad.push(format!("hover: no {sel}"));
                        }
                    }
                    _ => self.move_to(v[0].as_f64().unwrap() as f32, v[1].as_f64().unwrap() as f32),
                },
                "focus" => {
                    let r = self.eval(&format!("(function(){{var e=document.querySelector({});if(!e)return 'none';e.focus();return 'ok'}})()", serde_json::to_string(v.as_str().unwrap()).unwrap()));
                    if r != "ok" {
                        bad.push(format!("focus: {r}"));
                    }
                }
                "type" => self.type_text(v.as_str().unwrap()),
                "press" => {
                    let mut m = Modifiers::empty();
                    if o.get("ctrl").and_then(|x| x.as_bool()) == Some(true) {
                        m |= Modifiers::CONTROL;
                    }
                    if o.get("shift").and_then(|x| x.as_bool()) == Some(true) {
                        m |= Modifiers::SHIFT;
                    }
                    self.press(v.as_str().unwrap(), m);
                }
                "wait" => self.advance(v.as_f64().unwrap()),
                "wheel" => match self.centre_of(v[0].as_str().unwrap()) {
                    Some((x, y)) => self.wheel(x, y, v[1].as_f64().unwrap(), v[2].as_f64().unwrap()),
                    None => bad.push("wheel: no target".into()),
                },
                "drag" => match self.centre_of(v[0].as_str().unwrap()) {
                    Some((x, y)) => {
                        let (dx, dy) = (v[1].as_f64().unwrap() as f32, v[2].as_f64().unwrap() as f32);
                        self.move_to(x, y);
                        self.down(x, y);
                        for i in 1..=8 {
                            let f = i as f32 / 8.0;
                            self.advance(16.0);
                            self.move_to(x + dx * f, y + dy * f);
                        }
                        self.up(x + dx, y + dy);
                    }
                    None => bad.push("drag: no target".into()),
                },
                "eval" => {
                    let r = self.eval(v.as_str().unwrap());
                    if r.starts_with("ERR:") {
                        bad.push(r);
                    }
                }
                _ => bad.push(format!("unknown step {st}")),
            }
            // The reference browser takes about this long between steps; same here (timers due, rAF).
            self.advance(40.0);
        }
        bad
    }

    /// The text summary of the page (tests/html-js/probe.js).
    pub fn probe(&mut self) -> String {
        let js = include_str!("probe.js");
        self.eval(js)
    }
}

pub fn load(dir: &Path, file: &str) -> (String, PathBuf) {
    let p = dir.join(file);
    (std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())), dir.to_path_buf())
}
