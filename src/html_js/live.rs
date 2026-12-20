//! A live view's own thread: the Blitz document and the QuickJS runtime together, so that what a script asks of the
//! document is answered on the spot, and a script that never ends holds nobody but its own view.
//!
//! The thread sleeps in `recv` (or until the next timer) and nothing else: at rest it costs nothing. What wakes it
//! is a message —the scene's pointer, wheel, keys, a resize, a message from the logic— or a timer of its own script.
//! After each one the document is painted again if Blitz asked for it (`ShellProvider::request_redraw`) or an
//! animation is running, as often as once in a frame, and what was painted is handed over in a mailbox (`Shared`)
//! that the frame thread empties at the start of its round: it never waits for this thread, and this thread never
//! touches the card.

use super::dom;
use super::keys::{KeyInput, key_event};
use super::sandbox::{Provider, Sandbox};
use super::shell::{self, Grant, sys::Wanted};
use super::{DocHandle, FaultKind, HostHooks, JsFault, Limits, LogLevel, MOST_MESSAGE};
use crate::html::{Link, MOST_STRIPS, STRIP_ROWS, Strip, View};
use anyrender::{AntiAliasing, ImageRenderer, PaintScene as _};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, local_name, util::Color};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::events::*;
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::shell::{ColorScheme, ShellProvider, Viewport};
use blitz_traits::time::Timestamp;
use peniko::Fill;
use peniko::kurbo::Rect;
use rquickjs::{Context, Runtime};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One frame of the view's own clock, in milliseconds: it paints no oftener than this.
const FRAME_MS: f64 = 1000.0 / 60.0;
/// Three cuts in a row and the view is stopped.
const CUTS_TO_STOP: u32 = 3;
/// What a script may say to the log, and what is kept of it for `--check-html`.
const MOST_LOGS: usize = 400;

/// Where and how big the view is drawn: in device pixels. `height` 0 is «as tall as the document comes out».
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl Geometry {
    /// The layout viewport in device pixels: a document with no height of its own is laid out in 800 CSS rows, as the
    /// static ones are.
    fn viewport_px(&self) -> (u32, u32) {
        (self.width.max(1), if self.height > 0 { self.height } else { (800.0 * self.scale) as u32 })
    }
}

/// What the scene's input is, in the document's CSS pixels.
#[derive(Debug, Clone)]
pub enum Input {
    Move { x: f32, y: f32 },
    Leave,
    Down { x: f32, y: f32, button: u8 },
    Up { x: f32, y: f32, button: u8 },
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
    Key(KeyInput),
    Blur,
}

pub enum Msg {
    Input(Input),
    Resize(Geometry),
    /// `html.post`: a message of the scene, for `pleamar.on(name, …)`.
    Deliver(String, serde_json::Value),
    /// `html.theme`: `{ scheme, vars }`.
    Theme(serde_json::Value),
    /// The CSS of the image's `style:`, laid over the document's own.
    Style(String),
    /// A film's round: do what is due on the virtual clock, and answer when it is all done.
    Tick(Sender<()>),
    /// Put the document and the engine down (it is not seen); what is kept is its state and its last picture.
    Suspend,
    /// Make them again, from the state kept.
    Resume,
    /// The files changed: start again from them, with the state kept.
    Reload,
    /// A stopped view is let to try again.
    Restart,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    /// `pleamar.emit` of the script: it reaches the logic and, if the scene declares an event of that name, its rules.
    Script,
    /// Of the machinery: `ready`, `error`, `stopped`, `state`, `resume`: only the logic hears them.
    Status,
    /// A link pressed that the script did not stop: the scene's `on("link")`.
    Link,
}

#[derive(Debug, Clone)]
pub struct LiveEvent {
    pub name: String,
    pub data: serde_json::Value,
    pub kind: EventKind,
}

/// What a paint made: the picture of the view and the pixels of each of its strips.
pub struct Painted {
    pub view: Arc<View>,
    pub pixels: Vec<(u32, (u32, u32), Vec<u8>)>,
    /// The size or the strips changed from the paint before: what draws it is made again, not only painted.
    pub reshaped: bool,
    /// Pages the view no longer has.
    pub dropped: Vec<u32>,
}

#[derive(Default)]
pub struct Outbox {
    pub painted: Option<Painted>,
    pub events: Vec<LiveEvent>,
    pub logs: Vec<(LogLevel, String)>,
    /// The files the document is made of, with when they were last changed: a change starts the view again.
    pub watched: Vec<(PathBuf, std::time::SystemTime)>,
    pub stopped: Option<String>,
    pub asleep: bool,
    pub booted: bool,
    pub failed: Option<String>,
    pub stats: Stats,
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub cuts: u32,
    pub js_bytes: u64,
    pub boot_ms: f64,
    pub paints: u64,
    pub paint_ms: f64,
    pub last_paint_ms: f64,
    pub width: u32,
    pub height: u32,
}

/// What the thread and the frame thread share.
pub struct Shared {
    pub name: String,
    pub out: Mutex<Outbox>,
    /// What `pleamar.state.set` kept, for a sleep or a reload, and what `html.theme` said.
    pub state: Mutex<serde_json::Value>,
    pub theme: Mutex<serde_json::Value>,
    /// What survives a sleep: the pages the view paints into and how it was laid out when it was last painted.
    pub keep: Mutex<Keep>,
    /// Told when something is ready for the frame thread to take (a paint, an event).
    pub wake_render: Box<dyn Fn() + Send + Sync>,
    /// The thread is working on messages (the film waits for it to be done).
    pub idle: AtomicBool,
    /// Where messages for the view's thread go (set by whoever runs it): what comes back from the system and the
    /// network, off this thread, arrives here.
    pub inbox: Mutex<Option<Sender<Msg>>>,
    /// What the page asked of the system, for a check.
    pub wanted: Wanted,
}

impl Shared {
    pub fn new(name: &str, wake_render: Box<dyn Fn() + Send + Sync>) -> Arc<Shared> {
        Arc::new(Shared {
            name: name.to_owned(),
            out: Mutex::new(Outbox::default()),
            state: Mutex::new(serde_json::Value::Null),
            theme: Mutex::new(serde_json::json!({ "scheme": "light", "vars": {} })),
            keep: Mutex::new(Keep::default()),
            wake_render,
            idle: AtomicBool::new(true),
            inbox: Mutex::new(None),
            wanted: Wanted::default(),
        })
    }

    /// A message for the view's thread, from any thread: dropped if the view is gone.
    pub fn post(&self, m: Msg) {
        if let Some(tx) = self.inbox.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(m);
        }
    }

    pub fn out(&self) -> std::sync::MutexGuard<'_, Outbox> {
        self.out.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn event(&self, name: &str, data: serde_json::Value, kind: EventKind) {
        self.out().events.push(LiveEvent { name: name.to_owned(), data, kind });
        (self.wake_render)();
    }

    pub fn log(&self, level: LogLevel, text: &str) {
        let tag = match level {
            LogLevel::Log | LogLevel::Info | LogLevel::Debug => "",
            LogLevel::Warn => " (warning)",
            LogLevel::Error => " (error)",
        };
        eprintln!("html   · {}{tag}: {text}", self.name);
        let mut o = self.out();
        if o.logs.len() < MOST_LOGS {
            o.logs.push((level, text.to_owned()));
        }
    }
}

#[derive(Default)]
pub struct Keep {
    pub pages: Vec<u32>,
    pub shape: Option<(u32, u32, f32)>,
}

/// What a view is made from.
#[derive(Clone)]
pub struct Cfg {
    pub name: String,
    /// A path to a `.html` file or the HTML itself.
    pub text: String,
    pub dir: PathBuf,
    pub clear: bool,
    pub system: bool,
    pub fonts: FontContext,
    pub limits: Limits,
    /// What the scene gave the document to reach beyond its page: the system, if it is `system`, and the hosts.
    pub grant: Grant,
    /// A check (`--check-html`): what the page asks of the system is recorded and not done.
    pub dry: bool,
}

/// The deadline of the task that is running, and whether it was passed: what the engine's interrupt handler reads.
struct Budget {
    deadline: Cell<Option<Instant>>,
    tripped: Cell<bool>,
}

/// Blitz asks for a frame, and wants the cursor to be this: remembered, for the thread to look at.
struct Shell {
    redraw: Arc<AtomicBool>,
}

impl ShellProvider for Shell {
    fn request_redraw(&self) {
        self.redraw.store(true, Ordering::Release);
    }
}

/// A link pressed and not stopped by the script goes to the scene, as a text's does.
struct Nav(Arc<Shared>);

impl NavigationProvider for Nav {
    fn navigate_to(&self, options: NavigationOptions) {
        let url = options.url.to_string();
        // What points inside the document, or runs a script, is not a link of the scene.
        if url.contains('#') && options.url.fragment().is_some() && options.url.scheme() == "file" {
            return;
        }
        let href = if options.url.scheme() == "file" { options.url.path().to_owned() } else { url };
        self.0.event("link", serde_json::Value::String(href), EventKind::Link);
    }
}

/// The painter, kept between paints: a new one for each paint cost 2.7 ms of 840×600, this one 0.8 (it is reset
/// each time, or its commands pile up and a paint takes 14 to 40 ms).
#[derive(Default)]
pub struct Painter {
    renderers: Vec<((u32, u32), VelloCpuImageRenderer)>,
}

impl Painter {
    /// One strip of `rows` rows at the document's `top` (device pixels), painted over white or over nothing.
    pub fn strip(&mut self, doc: &mut BaseDocument, width: u32, rows: u32, top: u32, scale: f32, clear: bool) -> Vec<u8> {
        let at = match self.renderers.iter().position(|(k, _)| *k == (width, rows)) {
            Some(i) => i,
            None => {
                // A few sizes at most: the full strip and the last one of a document that grows.
                if self.renderers.len() >= 3 {
                    self.renderers.remove(0);
                }
                self.renderers.push(((width, rows), VelloCpuImageRenderer::new(width, rows)));
                self.renderers.len() - 1
            }
        };
        let renderer = &mut self.renderers[at].1;
        renderer.reset();
        let mut buf = Vec::new();
        renderer.render_to_vec(
            |scene| {
                if !clear {
                    scene.fill(Fill::NonZero, Default::default(), Color::WHITE, Default::default(), &Rect::new(0.0, 0.0, width as f64, rows as f64), AntiAliasing::Enabled);
                }
                paint_scene(scene, doc, scale as f64, width, rows, 0, top);
            },
            &mut buf,
        );
        buf
    }
}

/// How the view's own clock tells the time, in milliseconds since it was made.
pub type Clock = Rc<dyn Fn() -> f64>;

/// The real thing: what is awake in a thread.
pub struct Awake {
    // Drop order is the order of the fields, and it matters: the layer's bindings hold JavaScript values, so they go
    // before the context and the runtime (or QuickJS asserts in `JS_FreeRuntime`).
    bind: dom::Bindings,
    ctx: Context,
    rt: Runtime,
    /// What the page started (programs, sockets) ends with it.
    #[allow(dead_code)]
    shell: Option<shell::Guard>,
    pub sh: Arc<Shared>,
    cfg: Cfg,
    doc: DocHandle,
    pub sandbox: Arc<Sandbox>,
    budget: Rc<Budget>,
    painter: Painter,
    pub geom: Geometry,
    clock: Clock,
    redraw: Arc<AtomicBool>,
    /// What the script asked to be woken for, in the view's clock.
    next_wake: Option<f64>,
    next_paint_ok: f64,
    viewport: Rc<RefCell<[f64; 3]>>,
    consecutive_cuts: u32,
    pub stopped: Option<String>,
    wanted: Rc<Cell<bool>>,
    /// The file the document is, for the folder its paths start at.
    folder: PathBuf,
    /// Gone from here once a paint is made of it: a view that was painted at least once.
    painted_once: bool,
    /// The `<pleamar-slot>` rectangles last told, as the event's JSON (told again only when they change).
    slots: String,
    theme_css_node: Option<blitz_dom::NodeId>,
    style_css_node: Option<blitz_dom::NodeId>,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// The text of the document and the folder its relative paths start at.
fn read_document(text: &str, dir: &std::path::Path) -> Result<(String, PathBuf, Option<PathBuf>), String> {
    let t = text.trim_start();
    if t.starts_with('<') {
        return Ok((text.to_owned(), dir.to_owned(), None));
    }
    let written = t.trim();
    let path = match written.strip_prefix("file://") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(written),
    };
    let path = if path.is_relative() { dir.join(path) } else { path };
    let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > super::sandbox::MOST_FILE {
        return Err(format!("{}: too big for a document", path.display()));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let folder = path.parent().map(std::path::Path::to_owned).unwrap_or_default();
    Ok((String::from_utf8_lossy(&bytes).into_owned(), folder, Some(path)))
}

impl Awake {
    /// Makes the engine and the document, runs the scripts and paints the first picture. `state` is what the view had
    /// kept (a reload, a waking). Fails with why if there is no document.
    pub fn boot(cfg: &Cfg, sh: &Arc<Shared>, geom: Geometry, clock: Clock, resumed: bool) -> Result<Awake, String> {
        let t0 = Instant::now();
        let (html, folder, file) = read_document(&cfg.text, &cfg.dir)?;
        let sandbox = Sandbox::new(&folder);
        // The network the scene granted, if any: the hosts of its `permissions { }`.
        for h in &cfg.grant.permissions.hosts {
            sandbox.grant_host(h);
        }
        // The pictures of windows: only a `system` document that may use the `thumbnails` service.
        let p = &cfg.grant.permissions;
        sandbox.allow_thumbnails(cfg.grant.system && p.services.iter().any(|s| s == "thumbnails" || s == "thumbnails.*"));
        // What the document is made of, for the reload when one of them changes.
        let mut watched = Vec::new();
        if let Some(f) = &file {
            if let Ok(m) = std::fs::metadata(f).and_then(|m| m.modified()) {
                watched.push((f.clone(), m));
            }
        }
        let rt = Runtime::new().map_err(|e| e.to_string())?;
        rt.set_memory_limit(cfg.limits.memory);
        rt.set_max_stack_size(1 << 20);
        let budget = Rc::new(Budget { deadline: Cell::new(None), tripped: Cell::new(false) });
        {
            let b = budget.clone();
            rt.set_interrupt_handler(Some(Box::new(move || {
                if b.deadline.get().is_some_and(|d| Instant::now() > d) {
                    b.tripped.set(true);
                    return true;
                }
                false
            })));
        }
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        let redraw = Arc::new(AtomicBool::new(true));
        let (pw, ph) = geom.viewport_px();
        let scheme = if sh.theme.lock().unwrap_or_else(|e| e.into_inner())["scheme"] == "dark" { ColorScheme::Dark } else { ColorScheme::Light };
        let base = url_of_folder(&folder);
        let parsed = HtmlDocument::from_html(
            &html,
            DocumentConfig {
                base_url: base,
                net_provider: Some(Arc::new(Provider(sandbox.clone()))),
                navigation_provider: Some(Arc::new(Nav(sh.clone()))),
                shell_provider: Some(Arc::new(Shell { redraw: redraw.clone() })),
                // Without it `innerHTML` does nothing, and says nothing.
                html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
                font_ctx: Some(cfg.fonts.clone()),
                viewport: Some(Viewport::new(pw, ph, geom.scale, scheme)),
                ..Default::default()
            },
        );
        let doc = DocHandle::new(parsed.into());
        // Laid out, then again once what is local (pictures, styles, fonts) has arrived.
        doc.with(|d| {
            for _ in 0..3 {
                d.resolve_at_time_origin();
            }
        });
        let wanted = Rc::new(Cell::new(false));
        let hooks = hooks_for(cfg, sh, &sandbox, &clock, &wanted, &folder, geom);
        let hooks_viewport = hooks.viewport.clone();
        let bind = ctx.with(|c| dom::install(&c, doc.clone(), hooks)).map_err(|e| format!("the page's layer could not be installed: {e}"))?;
        // What the page may reach beyond itself: `pleamar.sys`, `run`, `spawn`, `fetch`, WebSocket…
        let post: shell::sys::Post = {
            let s = sh.clone();
            Arc::new(move |v| s.post(Msg::Deliver("@sys".to_owned(), v)))
        };
        let guard = ctx.with(|c| shell::install(&c, cfg.grant.clone(), &sandbox, &folder, post, cfg.dry, sh.wanted.clone())).map_err(|e| format!("the page's system layer could not be installed: {e}"))?;
        let mut me = Awake {
            sh: sh.clone(),
            cfg: cfg.clone(),
            rt,
            ctx,
            shell: Some(guard),
            doc,
            bind,
            sandbox,
            budget,
            painter: Painter::default(),
            geom,
            clock,
            redraw,
            next_wake: None,
            next_paint_ok: 0.0,
            viewport: hooks_viewport,
            consecutive_cuts: 0,
            stopped: None,
            wanted,
            folder,
            painted_once: false,
            slots: String::new(),
            theme_css_node: None,
            style_css_node: None,
        };
        me.sh.out().watched = watched;
        me.apply_theme_css();
        // The scripts, in the time of the load; `ready` once they ran, with the mistakes (told as they came).
        // (a script that throws is caught inside the layer: told by `report_page_errors`, the next one runs)
        let loaded = me.task("load", cfg.limits.load, |ctx, b| dom::run_scripts(ctx, b));
        if let Some(Err(f)) = loaded {
            me.report(&f);
        }
        if me.stopped.is_none() {
            me.after_task();
            let _ = me.paint(true);
        }
        let boot_ms = ms(t0);
        {
            let mut o = me.sh.out();
            o.booted = true;
            o.asleep = false;
            o.stopped = None;
            o.stats.boot_ms = boot_ms;
        }
        me.sh.event(if resumed { "resume" } else { "ready" }, serde_json::json!({ "ms": boot_ms }), EventKind::Status);
        Ok(me)
    }

    /// A task of JavaScript under the view's budget: what it does to the document stays if it ends, and is taken
    /// back if it is cut. `None` if it was cut (or the view is stopped).
    fn task<R>(&mut self, label: &str, patience: Duration, f: impl FnOnce(&rquickjs::Ctx<'_>, &dom::Bindings) -> Result<R, JsFault>) -> Option<Result<R, JsFault>> {
        if self.stopped.is_some() {
            return None;
        }
        let asked = self.redraw.load(Ordering::Acquire);
        self.bind.set_now((self.clock)());
        self.bind.begin_task();
        self.budget.tripped.set(false);
        self.budget.deadline.set(Some(Instant::now() + patience));
        let bind = &self.bind;
        let out = self.ctx.with(|ctx| {
            let r = f(&ctx, bind);
            // The promises that were settled: inside the same patience.
            while ctx.drain_jobs().is_err() {}
            r
        });
        self.budget.deadline.set(None);
        let cut = self.budget.tripped.get() || matches!(&out, Err(e) if e.kind.is_cut());
        if cut {
            // The deadline is down: the layer may run a little JavaScript of its own to put its timers back.
            let bind = &self.bind;
            self.ctx.with(|ctx| bind.abort_task(&ctx));
            // What the cut task threw before it was cut is not told: the task is taken back whole.
            self.bind.take_errors();
            self.bind.take_ran();
            // What the cut task asked to be painted is not wanted: the picture stays the last good one.
            self.redraw.store(asked, Ordering::Release);
            self.consecutive_cuts += 1;
            self.sh.out().stats.cuts += 1;
            let why = match &out {
                Err(e) if e.kind == FaultKind::OutOfMemory => format!("{label}: cut for going past the {} MB it may use", self.cfg.limits.memory >> 20),
                _ => format!("{label}: cut for taking more than {} ms", patience.as_millis()),
            };
            self.sh.log(LogLevel::Error, &why);
            self.sh.event("error", serde_json::json!({ "message": why, "cut": true }), EventKind::Status);
            if self.consecutive_cuts >= CUTS_TO_STOP {
                let reason = format!("stopped after {CUTS_TO_STOP} cuts in a row (the last: {why})");
                self.stop(reason);
            }
            return None;
        }
        self.bind.commit_task();
        // A look at the timers where none was due says nothing of the page: the cuts in a row go on counting (a
        // cut interval comes back at its time, and the third cut in a row stops the view).
        if self.bind.take_ran() > 0 || label != "timers" {
            self.consecutive_cuts = 0;
        }
        self.report_page_errors();
        Some(out)
    }

    fn stop(&mut self, reason: String) {
        self.sh.log(LogLevel::Error, &format!("the view is {reason}; its last good picture stays"));
        self.sh.out().stopped = Some(reason.clone());
        self.sh.event("stopped", serde_json::json!({ "reason": reason }), EventKind::Status);
        self.stopped = Some(reason);
        self.next_wake = None;
    }

    /// A mistake of the script, told to the log and to the scene with its line.
    fn report(&self, f: &JsFault) {
        self.sh.log(LogLevel::Error, &f.describe());
        self.sh.event("error", serde_json::json!({ "message": f.message, "line": f.line, "file": f.file }), EventKind::Status);
    }

    /// What the page threw in the task that just ended and nothing caught (a script, a listener, a timer): the layer
    /// already put it in the log, with its line; the scene is told too (`error`).
    fn report_page_errors(&self) {
        for f in self.bind.take_errors() {
            self.sh.event("error", serde_json::json!({ "message": f.message, "line": f.line, "file": f.file }), EventKind::Status);
        }
    }

    /// After a task: what the script set to wake it for.
    fn after_task(&mut self) {
        if self.stopped.is_some() {
            return;
        }
        let now = (self.clock)();
        let step = self.task("timers", self.cfg.limits.task, |ctx, b| dom::run_due(ctx, b, now));
        match step {
            Some(Ok(next)) => self.next_wake = next,
            Some(Err(f)) => {
                self.report(&f);
                self.next_wake = None;
            }
            // A cut: what was due is tried again soon; a page that is cut three times in a row is stopped.
            None => self.next_wake = self.stopped.is_none().then(|| (self.clock)() + 50.0),
        }
        self.wanted.set(false);
    }

    /// Whether anything on the page needs a new picture: Blitz asked for a frame, or something on it moves.
    fn wants_paint(&self) -> bool {
        self.redraw.load(Ordering::Acquire) || self.doc.with(|d| d.is_animating())
    }

    fn timestamp(&self) -> Timestamp {
        Timestamp::from_duration(Duration::from_secs_f64(((self.clock)() / 1000.0).max(0.0)))
    }

    /// The document laid out and painted into strips, handed to the frame thread. `first` paints whatever.
    pub fn paint(&mut self, first: bool) -> bool {
        if self.stopped.is_some() && !first {
            return false;
        }
        let t0 = Instant::now();
        self.redraw.store(false, Ordering::Release);
        let (w, scale, clear) = (self.geom.width.max(1), self.geom.scale, self.cfg.clear);
        let ts = self.timestamp();
        let fixed = self.geom.height;
        let content = self.doc.with(|d| {
            d.resolve_frame(ts);
            d.root_element().final_layout().size.height.max(1.0)
        });
        let most = STRIP_ROWS * MOST_STRIPS;
        let full = (content * scale).ceil().max(1.0) as u32;
        let (height, cut) = if fixed > 0 { (fixed.min(most), fixed > most) } else if full > most { (most, true) } else { (full, false) };
        // Strips: a document that grows is painted from its top, scrolled to each strip; a fixed one keeps its own
        // scroll and is painted through the offset.
        let mut rows_of = Vec::new();
        let mut top = 0;
        while top < height {
            let rows = STRIP_ROWS.min(height - top);
            rows_of.push((top, rows));
            top += rows;
        }
        let shape = (w, height, scale);
        let mut dropped = Vec::new();
        let (reshaped, pages) = {
            let mut keep = self.sh.keep.lock().unwrap_or_else(|e| e.into_inner());
            let reshaped = keep.shape != Some(shape) || keep.pages.len() != rows_of.len();
            while keep.pages.len() > rows_of.len() {
                dropped.extend(keep.pages.pop());
            }
            while keep.pages.len() < rows_of.len() {
                keep.pages.push(crate::html::alloc_live_page());
            }
            keep.shape = Some(shape);
            (reshaped, keep.pages.clone())
        };
        let mut pixels = Vec::with_capacity(rows_of.len());
        let mut strips = Vec::with_capacity(rows_of.len());
        let painter = &mut self.painter;
        for (k, (top, rows)) in rows_of.iter().copied().enumerate() {
            let rgba = self.doc.with(|d| {
                if fixed == 0 && rows_of.len() > 1 {
                    d.set_viewport_scroll(blitz_dom::Point { x: 0.0, y: top as f64 / scale as f64 });
                    let b = painter.strip(d, w, rows, 0, scale, clear);
                    d.set_viewport_scroll(blitz_dom::Point { x: 0.0, y: 0.0 });
                    b
                } else {
                    painter.strip(d, w, rows, top, scale, clear)
                }
            });
            pixels.push((pages[k], (w, rows), rgba));
            strips.push(Strip { page: pages[k], top, height: rows });
        }
        let links = self.doc.with(|d| collect_links(d));
        // Where the page's `<pleamar-slot>`s are, for the scene to draw its own elements there (`slots` status event).
        let slots = self.doc.with(|d| collect_slots(d)).to_string();
        if slots != self.slots {
            if slots != "[]" || !self.slots.is_empty() {
                self.sh.event("slots", serde_json::from_str(&slots).unwrap_or_default(), EventKind::Status);
            }
            self.slots = slots;
        }
        let view = Arc::new(View { width: w, height, scale, cut, strips, links });
        self.painted_once = true;
        let took = ms(t0);
        {
            let mut o = self.sh.out();
            // The styles, scripts and pictures it has read since: a change in any of them starts the view again.
            for f in self.sandbox.read_files() {
                if !o.watched.iter().any(|(p, _)| *p == f) {
                    if let Ok(m) = std::fs::metadata(&f).and_then(|m| m.modified()) {
                        o.watched.push((f, m));
                    }
                }
            }
            // A paint the frame thread never took: what it dropped is still to be dropped, and its textures are out of date.
            let (before, mut dropped) = match o.painted.take() {
                Some(p) => (p.reshaped, [p.dropped, dropped].concat()),
                None => (false, dropped),
            };
            dropped.sort_unstable();
            dropped.dedup();
            dropped.retain(|d| !view.strips.iter().any(|s| s.page == *d));
            o.painted = Some(Painted { view, pixels, reshaped: reshaped || before, dropped });
            o.stats.paints += 1;
            o.stats.paint_ms += took;
            o.stats.last_paint_ms = took;
            o.stats.width = w;
            o.stats.height = height;
            o.stats.js_bytes = self.rt.memory_usage().memory_used_size as u64;
        }
        self.next_paint_ok = (self.clock)() + FRAME_MS;
        (self.sh.wake_render)();
        true
    }

    /// What to do after anything: timers due, a paint if one is wanted and it is time. Returns when to be woken next
    /// (in the view's clock), if ever.
    pub fn settle(&mut self) -> Option<f64> {
        if self.stopped.is_some() {
            return None;
        }
        let now = (self.clock)();
        if self.next_wake.is_some_and(|t| t <= now) || self.wanted.get() {
            self.after_task();
        }
        let now = (self.clock)();
        let wants = self.wants_paint();
        if wants && now >= self.next_paint_ok {
            let _ = self.paint(false);
        }
        let now = (self.clock)();
        let animating = self.doc.with(|d| d.is_animating());
        let mut wake = self.next_wake;
        if wants || animating {
            let at = self.next_paint_ok.max(now);
            wake = Some(wake.map_or(at, |w| w.min(at)));
        }
        wake
    }

    /// An input of the scene into the document.
    pub fn input(&mut self, i: Input) {
        if self.stopped.is_some() {
            return;
        }
        let ts = self.timestamp();
        let events: Vec<UiEvent> = match i {
            Input::Move { x, y } => vec![UiEvent::new(UiEventData::PointerMove(pointer(x, y, 0, true)), ts)],
            Input::Leave => vec![UiEvent::new(UiEventData::PointerLeave(pointer(-1.0, -1.0, 0, false)), ts)],
            Input::Down { x, y, button } => vec![UiEvent::new(UiEventData::PointerMove(pointer(x, y, 1 << button.min(2), true)), ts), UiEvent::new(UiEventData::PointerDown(pointer_button(x, y, button, true)), ts)],
            Input::Up { x, y, button } => vec![UiEvent::new(UiEventData::PointerUp(pointer_button(x, y, button, false)), ts)],
            Input::Wheel { x, y, dx, dy } => vec![UiEvent::new(UiEventData::Wheel(wheel(x, y, dx, dy)), ts)],
            Input::Key(k) => {
                let ev = key_event(&k);
                vec![UiEvent::new(if k.down { UiEventData::KeyDown(ev) } else { UiEventData::KeyUp(ev) }, ts)]
            }
            Input::Blur => {
                self.doc.with(|d| d.clear_focus());
                return;
            }
        };
        // Blitz works out the target from the layout as it stands: the document is laid out first.
        self.doc.with(|d| d.resolve_frame(ts));
        for ev in events {
            let step = self.task("event", self.cfg.limits.task, |ctx, b| dom::dispatch(ctx, b, ev));
            if let Some(Err(f)) = step {
                self.report(&f);
            }
            if self.stopped.is_some() {
                return;
            }
        }
    }

    /// A message of the scene to the script.
    pub fn deliver(&mut self, name: &str, msg: serde_json::Value) {
        if msg.to_string().len() > MOST_MESSAGE {
            self.sh.log(LogLevel::Error, &format!("html.post(\"{name}\"): the message is over {MOST_MESSAGE} bytes"));
            return;
        }
        let step = self.task("message", self.cfg.limits.task, |ctx, b| {
            dom::deliver(ctx, b, name, msg)
        });
        if let Some(Err(f)) = step {
            self.report(&f);
        }
    }

    /// The scene's viewport changed.
    pub fn resize(&mut self, g: Geometry) {
        if g == self.geom {
            return;
        }
        self.geom = g;
        let (pw, ph) = g.viewport_px();
        let scheme = self.scheme();
        self.doc.with(|d| d.set_viewport(Viewport::new(pw, ph, g.scale, scheme)));
        if let Ok(mut v) = self.viewport.try_borrow_mut() {
            *v = [g.width as f64 / g.scale as f64, ph as f64 / g.scale as f64, g.scale as f64];
        }
        self.redraw.store(true, Ordering::Release);
    }

    fn scheme(&self) -> ColorScheme {
        if self.sh.theme.lock().unwrap_or_else(|e| e.into_inner())["scheme"] == "dark" { ColorScheme::Dark } else { ColorScheme::Light }
    }

    /// The scene's theme changed: the scheme of the document, its variables, and what the script is told.
    pub fn theme(&mut self, t: serde_json::Value) {
        *self.sh.theme.lock().unwrap_or_else(|e| e.into_inner()) = t.clone();
        let (pw, ph) = self.geom.viewport_px();
        let scheme = self.scheme();
        self.doc.with(|d| d.set_viewport(Viewport::new(pw, ph, self.geom.scale, scheme)));
        self.apply_theme_css();
        self.deliver("theme", t);
        self.redraw.store(true, Ordering::Release);
    }

    /// The theme's variables as a `:root { --name: value }` rule in a style of the document's own.
    fn apply_theme_css(&mut self) {
        let theme = self.sh.theme.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // A slot is a block unless the page says otherwise (`:where` has no weight: any rule of the page wins).
        let mut css = String::from(":where(pleamar-slot) { display: block; } :root {");
        if let Some(vars) = theme["vars"].as_object() {
            for (k, v) in vars {
                let k: String = k.trim_start_matches('-').chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
                let v = match v {
                    serde_json::Value::String(s) => s.replace([';', '{', '}'], ""),
                    other => other.to_string(),
                };
                css.push_str(&format!(" --{k}: {v};"));
            }
        }
        css.push_str(" }");
        self.theme_css_node = Some(self.put_style(self.theme_css_node, &css));
    }

    /// The CSS of the image's `style:`: laid over the document's own.
    pub fn style(&mut self, css: &str) {
        self.style_css_node = Some(self.put_style(self.style_css_node, css));
        self.redraw.store(true, Ordering::Release);
    }

    /// A `<style>` of ours at the end of the head, with this text (made the first time, its text set after).
    fn put_style(&mut self, node: Option<blitz_dom::NodeId>, css: &str) -> blitz_dom::NodeId {
        self.doc.with(|d| {
            if let Some(n) = node.filter(|n| d.get_node(*n).is_some()) {
                d.mutate().set_node_text(n, css);
                return n;
            }
            let head = d.query_selector("head").ok().flatten().unwrap_or_else(|| d.root_element().id);
            let mut m = d.mutate();
            let style = m.create_element(blitz_dom::QualName::new(None, blitz_dom::ns!(html), local_name!("style")), Vec::new());
            let text = m.create_text_node(css);
            m.append_children(style, &[text]);
            m.append_children(head, &[style]);
            style
        })
    }

    pub fn memory(&self) -> u64 {
        self.rt.memory_usage().memory_used_size as u64
    }

    pub fn folder(&self) -> &std::path::Path {
        &self.folder
    }

    /// When to wake next, with nothing else known.
    pub fn next_wake(&self) -> Option<f64> {
        self.next_wake
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.is_some()
    }
}

fn hooks_for(cfg: &Cfg, sh: &Arc<Shared>, sandbox: &Arc<Sandbox>, clock: &Clock, wanted: &Rc<Cell<bool>>, folder: &std::path::Path, geom: Geometry) -> HostHooks {
    let viewport = Rc::new(RefCell::new([geom.width as f64 / geom.scale as f64, geom.viewport_px().1 as f64 / geom.scale as f64, geom.scale as f64]));
    let (s1, s2, s3, s4, s5) = (sh.clone(), sh.clone(), sh.clone(), sh.clone(), sh.clone());
    let (sb, w, c) = (sandbox.clone(), wanted.clone(), clock.clone());
    HostHooks {
        now: c,
        emit: Rc::new(move |name, value| s1.event(name, value, EventKind::Script)),
        state_get: Rc::new(move || s2.state.lock().unwrap_or_else(|e| e.into_inner()).clone()),
        state_set: Rc::new(move |v| {
            if v.to_string().len() > MOST_MESSAGE {
                s3.log(LogLevel::Error, &format!("pleamar.state.set: the state is over {MOST_MESSAGE} bytes"));
                return;
            }
            *s3.state.lock().unwrap_or_else(|e| e.into_inner()) = v.clone();
            s3.event("state", v, EventKind::Status);
        }),
        theme: Rc::new(move || s4.theme.lock().unwrap_or_else(|e| e.into_inner()).clone()),
        log: Rc::new(move |level, text| s5.log(level, text)),
        wake: Rc::new(move || w.set(true)),
        read_text: Rc::new(move |p| sb.read_text(p)),
        base_dir: Rc::from(folder),
        name: Rc::from(cfg.name.as_str()),
        system: cfg.system,
        viewport,
    }
}

fn url_of_folder(folder: &std::path::Path) -> Option<String> {
    blitz_traits::net::Url::from_directory_path(folder).ok().map(|u| u.to_string())
}

/// The links of the document where they are, in CSS pixels from its top left corner (as the static document's).
pub fn collect_links(doc: &BaseDocument) -> Vec<Link> {
    let mut links = Vec::new();
    doc.visit(|_, node| {
        let Some(e) = node.element_data() else { return };
        if e.name.local != local_name!("a") {
            return;
        }
        let Some(href) = e.attr(local_name!("href")).map(str::trim) else { return };
        if href.is_empty() || href.starts_with('#') || href.len() >= 11 && href[..11].eq_ignore_ascii_case("javascript:") {
            return;
        }
        let href: Arc<str> = href.into();
        let mut add = |l: f32, t: f32, r: f32, b: f32| {
            if r > l && b > t {
                links.push(Link { rect: [l, t, r, b], href: href.clone() });
            }
        };
        match (node.inline_fragment_boxes(), node.inline_root_ancestor()) {
            (Some(boxes), Some(root)) => {
                let o = root.absolute_position(0.0, 0.0);
                for b in boxes {
                    add(o.x + b.left, o.y + b.top, o.x + b.right, o.y + b.bottom);
                }
            }
            _ => {
                let (o, s) = (node.absolute_position(0.0, 0.0), node.final_layout().size);
                add(o.x, o.y, o.x + s.width, o.y + s.height);
            }
        }
    });
    links
}

/// The `<pleamar-slot id="x">` elements of the page and where each is, in document pixels: `[{id, x, y, width, height}]`.
pub fn collect_slots(doc: &BaseDocument) -> serde_json::Value {
    let mut out = Vec::new();
    doc.visit(|_, node| {
        let Some(e) = node.element_data() else { return };
        if &*e.name.local != "pleamar-slot" {
            return;
        }
        let id = e.attr(local_name!("id")).unwrap_or_default();
        let (o, s) = (node.absolute_position(0.0, 0.0), node.final_layout().size);
        out.push(serde_json::json!({ "id": id, "x": o.x, "y": o.y, "width": s.width, "height": s.height }));
    });
    serde_json::Value::Array(out)
}

fn coords(x: f32, y: f32) -> PointerCoords {
    PointerCoords { page_x: x, page_y: y, screen_x: x, screen_y: y, client_x: x, client_y: y }
}

fn button_of(b: u8) -> (MouseEventButton, MouseEventButtons) {
    match b {
        0 => (MouseEventButton::Main, MouseEventButtons::Primary),
        1 => (MouseEventButton::Secondary, MouseEventButtons::Secondary),
        _ => (MouseEventButton::Auxiliary, MouseEventButtons::Auxiliary),
    }
}

/// A pointer that moves; `held` the buttons down (bits of the scene's: 1 left, 2 right, 4 middle).
fn pointer(x: f32, y: f32, held: u8, down: bool) -> BlitzPointerEvent {
    let mut buttons = MouseEventButtons::None;
    for (bit, b) in [(1u8, MouseEventButtons::Primary), (2, MouseEventButtons::Secondary), (4, MouseEventButtons::Auxiliary)] {
        if held & bit != 0 {
            buttons |= b;
        }
    }
    BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords: coords(x, y),
        button: MouseEventButton::Main,
        buttons,
        mods: Default::default(),
        details: PointerDetails { pressure: if down && held != 0 { 0.5 } else { 0.0 }, ..Default::default() },
        element: Point::default(),
        active_pointers: Default::default(),
    }
}

fn pointer_button(x: f32, y: f32, b: u8, down: bool) -> BlitzPointerEvent {
    let (button, buttons) = button_of(b);
    BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords: coords(x, y),
        button,
        buttons: if down { buttons } else { MouseEventButtons::None },
        mods: Default::default(),
        details: PointerDetails { pressure: if down { 0.5 } else { 0.0 }, ..Default::default() },
        element: Point::default(),
        active_pointers: Default::default(),
    }
}

fn wheel(x: f32, y: f32, dx: f32, dy: f32) -> BlitzWheelEvent {
    BlitzWheelEvent {
        // A notch of the scene's wheel is a few lines of text.
        delta: BlitzWheelDelta::Lines(dx as f64, dy as f64),
        phase: Default::default(),
        source: BlitzWheelSource::Wheel,
        coords: coords(x, y),
        buttons: MouseEventButtons::None,
        mods: Default::default(),
        element: Point::default(),
    }
}

/// The loop of a view's thread: wait for a message or the next wake, deal with it, settle. Ends with what to do next.
pub enum Exit {
    Quit,
    Suspend,
    Reload,
}

/// The messages of one turn of the loop. `real` waits on the system's clock for the timers; a film's clock is
/// virtual and only moves when a round says so (`Msg::Tick`).
pub fn run(a: &mut Awake, rx: &Receiver<Msg>, virtual_clock: bool) -> Exit {
    loop {
        a.sh.idle.store(true, Ordering::Release);
        let wake = a.settle();
        let msg = match (wake, virtual_clock) {
            (Some(at), false) => {
                let wait = (at - (a.clock)()).max(0.0);
                match rx.recv_timeout(Duration::from_secs_f64(wait / 1000.0)) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return Exit::Quit,
                }
            }
            _ => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return Exit::Quit,
            },
        };
        a.sh.idle.store(false, Ordering::Release);
        match msg {
            None => {}
            Some(Msg::Quit) => return Exit::Quit,
            Some(Msg::Suspend) => return Exit::Suspend,
            Some(Msg::Reload) => return Exit::Reload,
            Some(Msg::Restart) => {
                if a.stopped.is_some() {
                    return Exit::Reload;
                }
            }
            Some(Msg::Resume) => {}
            Some(Msg::Input(i)) => a.input(i),
            Some(Msg::Resize(g)) => a.resize(g),
            Some(Msg::Deliver(name, v)) => a.deliver(&name, v),
            Some(Msg::Theme(t)) => a.theme(t),
            Some(Msg::Style(css)) => a.style(&css),
            Some(Msg::Tick(reply)) => {
                // The film's round: everything before it is done, and the timers and the paint that are due.
                a.settle();
                let _ = reply.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The CPU a thread has used, in clock ticks (user + system), from /proc.
    #[cfg(target_os = "linux")]
    fn thread_ticks() -> u64 {
        let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
        let after = &stat[stat.rfind(')').unwrap() + 2..];
        let f: Vec<&str> = after.split(' ').collect();
        f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
    }

    /// A view on the real clock, left alone: the ticks its thread used while it waited, for a page with `script`.
    #[cfg(target_os = "linux")]
    fn idle_ticks(script: &str, wait: Duration) -> u64 {
        let html = format!("<body><p id='p'>idle</p><script>{script}</script></body>");
        std::thread::scope(|s| {
            s.spawn(|| {
                let cfg = Cfg { name: "idle".into(), text: html.clone(), dir: std::env::temp_dir(), clear: false, system: false, fonts: FontContext::default(), limits: crate::html_js::Limits::for_view(false), grant: Grant::default(), dry: false };
                let sh = Shared::new("idle", Box::new(|| {}));
                let t0 = Instant::now();
                let clock: Clock = Rc::new(move || t0.elapsed().as_secs_f64() * 1000.0);
                let mut a = Awake::boot(&cfg, &sh, Geometry { width: 300, height: 0, scale: 1.0 }, clock, false).expect("boots");
                let (tx, rx) = std::sync::mpsc::channel::<Msg>();
                // Ends after `wait`: the quit comes from another thread.
                let quit = tx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(wait);
                    let _ = quit.send(Msg::Quit);
                });
                // Settle what the boot left to do, then count what the waiting costs.
                a.settle();
                let before = thread_ticks();
                let t = Instant::now();
                run(&mut a, &rx, false);
                assert!(t.elapsed() >= wait / 2);
                let used = thread_ticks() - before;
                *RESULT.lock().unwrap() = used;
            });
        });
        let used = *RESULT.lock().unwrap();
        used
    }

    static RESULT: Mutex<u64> = Mutex::new(0);

    /// «Rest = 0 % CPU»: a page with nothing scheduled costs its thread nothing while it waits, and one with a
    /// timer a second apart costs next to nothing.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_view_at_rest_uses_no_cpu() {
        let none = idle_ticks("", Duration::from_secs(3));
        assert!(none <= 1, "a page with nothing scheduled used {none} ticks (10 ms each) in 3 s");
        let timer = idle_ticks("let n = 0; setInterval(function () { n++; document.getElementById('p').textContent = 'tick ' + n; }, 1000);", Duration::from_secs(3));
        println!("idle view: {none} ticks with nothing, {timer} ticks with a 1 s timer, in 3 s");
        assert!(timer <= 8, "a 1 s timer used {timer} ticks in 3 s");
    }
}
